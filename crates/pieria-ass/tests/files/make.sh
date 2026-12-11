#!/bin/sh
# Makes the reference pictures in this folder: each script drawn by ffmpeg's `ass` filter
# (libass), run as a black box, on a black 640x360 RGB frame, half a second into each second,
# as PNG files named after the script and the second (`tags-03.png`). The fonts are the two
# in `fonts/` (OFL, see `fonts/OFL.txt`). The wrapping script is drawn once for each
# WrapStyle, 0 to 3. Run it from this folder with an ffmpeg built with libass, named by
# FFMPEG if it isn't `ffmpeg`; the pictures are committed, so this is only needed to change
# them. They were made with ffmpeg 8.1.3 and libass 0.17.5; another libass may differ.
set -eu

ffmpeg=${FFMPEG:-ffmpeg}
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

draw() { # script, name of the pictures, seconds
  "$ffmpeg" -hide_banner -loglevel error -y \
    -f lavfi -i "color=black:size=640x360:rate=2:duration=$3" \
    -vf "format=rgb24,ass=$1:fontsdir=fonts,select=mod(n\,2)" \
    -fps_mode passthrough -pred mixed -start_number 0 "$2-%02d.png"
}

draw styles.ass styles 11
draw tags.ass tags 15
draw collide.ass collide 6
draw bidi.ass bidi 2
draw converted.ass converted 4
for style in 0 1 2 3; do
  sed "s/^WrapStyle: 0/WrapStyle: $style/" wrap.ass > "$work/wrap$style.ass"
  draw "$work/wrap$style.ass" "wrap$style" 3
done
