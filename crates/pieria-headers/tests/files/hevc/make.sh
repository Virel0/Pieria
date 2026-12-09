#!/bin/sh
# Makes the HEVC streams in this folder with ffmpeg's libx265 encoder run as a black box, a few
# frames of a generated picture each, and records what ffmpeg's trace_headers filter prints for
# their parameter sets and slice headers (NAME.trace: bit position, field, bits, value), which the
# tests compare with Pieria's reading. SEI units are dropped and x265's own SEI is turned off, as
# nothing reads them here. Run it from this folder; the files are committed, so this is only
# needed to change them.
set -eu

quiet='-hide_banner -loglevel error -y -bitexact'
pattern() { printf 'testsrc2=size=%s:rate=24' "$1"; }
x265='info=0:log-level=error'

encode() {
  name=$1
  shift
  # shellcheck disable=SC2086
  ffmpeg $quiet "$@" -bsf:v 'filter_units=remove_types=39|40' -f hevc "$name.h265"
  # The fields of every unit after the first packet starts (the extradata repeats them), as
  # "position name bits value".
  ffmpeg -hide_banner -loglevel trace -i "$name.h265" -c copy -bsf:v trace_headers -f null - 2>&1 |
    sed -n 's/^\[trace_headers @ [0-9a-fx]*\] //p' |
    awk '/^Packet:/ { on = 1; next }
         on && /^(Video|Sequence|Picture) Parameter Set$|^Slice Segment Header$/ { print; next }
         on && $1 ~ /^[0-9]+$/ { print $1, $2, $(NF - 2), $NF }' > "$name.trace"
}

# Open GOPs: B-pyramids of three B-frames, an I picture every 8 frames as a CRA picture whose
# leading pictures are RASL, and weighted prediction for P and B slices on a fade in.
encode open-gop -f lavfi -i "$(pattern 64x64)" -frames:v 20 -vf fade=in:0:20 -c:v libx265 \
  -preset medium -x265-params \
  "$x265:bframes=3:b-pyramid=1:keyint=8:min-keyint=8:scenecut=0:open-gop=1:weightp=1:weightb=1:ref=3"

# Three slices a picture, each with wavefront entry points, on 16x16 coding tree blocks, with
# deblocking offsets, sign hiding and transform skipping.
encode slices -f lavfi -i "$(pattern 64x64)" -frames:v 6 -c:v libx265 -preset medium \
  -x265-params "$x265:ctu=16:min-cu-size=8:slices=3:wpp=1:bframes=2:deblock=-2,1:signhide=1:tskip=1"

# Main 10 with the default scaling lists, HRD parameters, a colour description, chroma sample
# locations and a sample aspect ratio, chroma QP offsets, lossless coding units, constrained
# intra prediction, closed GOPs (IDR with RADL pictures) and no SAO.
encode main10 -f lavfi -i "$(pattern 64x64)" -frames:v 10 -pix_fmt yuv420p10le -c:v libx265 \
  -preset medium -x265-params \
  "$x265:scaling-list=default:hrd=1:colorprim=bt2020:transfer=smpte2084:colormatrix=bt2020nc:chromaloc=2:sar=4\\:3:overscan=show:vbv-maxrate=500:vbv-bufsize=1000:cbqpoffs=2:crqpoffs=-3:cu-lossless=1:constrained-intra=1:keyint=6:min-keyint=6:open-gop=0:radl=2:bframes=2:sao=0"

# Three temporal sub-layers, with sub-layer non-reference pictures.
encode sublayers -f lavfi -i "$(pattern 64x64)" -frames:v 12 -c:v libx265 -preset medium \
  -x265-params "$x265:temporal-layers=3:bframes=3:keyint=12"

# Short-term reference picture sets in the sequence parameter set, which x265 only writes in its
# second pass. One GOP only: the parameter sets x265 repeats at the next leave the sets out while
# its slices still name them, which ffmpeg refuses too.
stats=$(mktemp -d)
sets="$x265:bframes=3:keyint=32:min-keyint=32:scenecut=0:multi-pass-opt-rps=1:stats=$stats/x265.log"
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$(pattern 64x64)" -frames:v 24 -c:v libx265 -b:v 100k \
  -x265-params "$sets:pass=1" -f null -
encode sps-sets -f lavfi -i "$(pattern 64x64)" -frames:v 24 -c:v libx265 -b:v 100k \
  -x265-params "$sets:pass=2"
rm -r "$stats"

# Scaling lists of x265's own: each list counted up from a start in raster order, chroma V the
# same as chroma U, which x265 sends as a prediction from the list before; DC factors three past
# each list's start. Inter lists start one past intra's: given the same 32x32 lists, x265 sends
# the inter one as a prediction from three lists back, which H.265 doesn't allow and ffmpeg
# refuses.
scaling_lists() {
  for size in 4X4 8X8 16X16 32X32; do
    n=8
    [ $size = 4X4 ] && n=4
    for kind in INTRA INTER; do
      for comp in LUMA CHROMAU CHROMAV; do
        [ $size = 32X32 ] && [ $comp != LUMA ] && continue
        start=$((${#kind} + ${#size} * 3 + ${#comp}))
        [ $comp = CHROMAV ] && start=$((${#kind} + ${#size} * 3 + 7))
        [ $kind = INTER ] && start=$((start + 1))
        echo "${kind}${size}_${comp} ="
        awk -v n=$n -v s=$start 'BEGIN { for (r = 0; r < n; r++) { line = ""
          for (c = 0; c < n; c++) line = line (c ? "," : "") (s + r * n + c); print line } }'
        if [ $size = 16X16 ] || [ $size = 32X32 ]; then
          echo "${kind}${size}_${comp}_DC ="
          echo $((start + 3))
        fi
      done
    done
  done
}
lists=$(mktemp -d)
scaling_lists > "$lists/lists.txt"
encode scaling -f lavfi -i "$(pattern 64x64)" -frames:v 2 -c:v libx265 -preset medium \
  -x265-params "$x265:scaling-list=$lists/lists.txt"
rm -r "$lists"

# Streams for the decoded picture buffer's tests, without traces: a B-pyramid of seven B-frames
# with four references and closed GOPs (an IDR picture halfway); open-gop cut at its first CRA
# picture, as a random access starts, whose RASL pictures can't be decoded; cut a few pictures
# before that, with the parameter sets put back in front, so the stream starts with pictures to
# skip; and the whole of open-gop, an end of sequence, then the cut again.
stream() {
  name=$1
  shift
  # shellcheck disable=SC2086
  ffmpeg $quiet "$@" -bsf:v 'filter_units=remove_types=39|40' -f hevc "$name.h265"
}
stream pyramid -f lavfi -i "$(pattern 64x64)" -frames:v 24 -c:v libx265 -preset medium \
  -x265-params "$x265:bframes=7:b-pyramid=1:ref=4:keyint=12:min-keyint=12:scenecut=0:open-gop=0:b-adapt=0"
# The second keyframe packet of open-gop is its first CRA picture, with its parameter sets.
cra=$(ffprobe -v error -show_entries packet=pos,flags -of csv=p=0 open-gop.h265 |
  awk -F, '$2 ~ /K/ { n++ } n == 2 { print $1; exit }')
tail -c +$((cra + 1)) open-gop.h265 > cut.h265
before=$(ffprobe -v error -show_entries packet=pos -of csv=p=0 open-gop.h265 |
  awk -v cra="$cra" '$1 < cra { p[n++] = $1 } END { print p[n - 3] }')
# shellcheck disable=SC2086
ffmpeg $quiet -i open-gop.h265 -frames:v 1 -c copy -bsf:v filter_units=pass_types=32-34 \
  -f hevc params.tmp
{ cat params.tmp; tail -c +$((before + 1)) open-gop.h265; } > mid.h265
rm params.tmp
{ cat open-gop.h265; printf '\000\000\001\110\001'; cat cut.h265; } > eos.h265

# For every stream: NAME.order, each frame ffprobe puts out, in output order, as the index of
# its access unit in decoding order (found by its packet's position).
for name in open-gop slices main10 sublayers sps-sets scaling pyramid cut mid eos; do
  ffprobe -v fatal -show_entries packet=pos -of csv=p=0 "$name.h265" > packets.tmp
  ffprobe -v fatal -select_streams v -show_entries frame=pkt_pos -of csv=p=0 "$name.h265" |
    awk 'NR == FNR { rank[$1] = NR - 1; next } { printf "%s%s", sep, rank[$1]; sep = " " }
         END { print "" }' packets.tmp - > "$name.order"
  rm packets.tmp
done
