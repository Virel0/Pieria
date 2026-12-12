#!/bin/sh
# Makes the reference pictures in this folder: each script drawn by ffmpeg's `ass` filter
# (libass), run as a black box, on a black 640x360 RGB frame, half a second into each second,
# as PNG files named after the script and the second (`tags-03.png`). The fonts are the two
# in `fonts/` (OFL, see `fonts/OFL.txt`). The wrapping script is drawn once for each
# WrapStyle, 0 to 3. Run it from this folder with an ffmpeg built with libass, named by
# FFMPEG if it isn't `ffmpeg`; the pictures are committed, so this is only needed to change
# them. They were made with ffmpeg 8.1.3 and libass 0.17.5; another libass may differ.
#
# The same scripts are drawn again with no fonts folder and fontconfig shown only the font
# built into Pieria (`../../fonts/NotoSans-Regular.ttf`), so every family the scripts name is
# missing and libass falls back to Noto Sans, as Pieria does (`noto-tags-03.png`).
set -eu

ffmpeg=${FFMPEG:-ffmpeg}
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

draw() { # script, name of the pictures, seconds, fonts folder option
  "$ffmpeg" -hide_banner -loglevel error -y \
    -f lavfi -i "color=black:size=640x360:rate=2:duration=$3" \
    -vf "format=rgb24,ass=$1$4,select=mod(n\,2)" \
    -fps_mode passthrough -pred mixed -start_number 0 "$2-%02d.png"
}

all() { # prefix of the pictures' names, fonts folder option
  draw styles.ass "$1styles" 11 "$2"
  draw tags.ass "$1tags" 15 "$2"
  draw collide.ass "$1collide" 6 "$2"
  draw bidi.ass "$1bidi" 2 "$2"
  draw converted.ass "$1converted" 4 "$2"
  for style in 0 1 2 3; do
    sed "s/^WrapStyle: 0/WrapStyle: $style/" wrap.ass > "$work/wrap$style.ass"
    draw "$work/wrap$style.ass" "$1wrap$style" 3 "$2"
  done
}

all "" ":fontsdir=fonts"

cat > "$work/fonts.conf" <<END
<?xml version="1.0"?>
<!DOCTYPE fontconfig SYSTEM "fonts.dtd">
<fontconfig>
  <dir>$(cd ../../fonts && pwd)</dir>
  <cachedir>$work/cache</cachedir>
</fontconfig>
END
FONTCONFIG_FILE="$work/fonts.conf" all noto- ""
