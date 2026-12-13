#!/bin/sh
# Makes the test files: short TrueHD streams from ffmpeg's encoder (`-c:a truehd -strict -2`),
# run as a black box on generated tones, raw and in Matroska, at each rate family and depth it
# makes. Then reference.py records what ffmpeg's decoder made of each in reference.txt. Run from
# this folder; needs ffmpeg and python3.
set -eu
quiet='-hide_banner -loglevel error -y'

tone() { printf '%s*sin(%s*2*PI*t)' "$2" "$1"; }
stereo="$(tone 440 0.5)|$(tone 660 0.4)"
surround="$(tone 300 0.4)|$(tone 500 0.3)|$(tone 700 0.5)|$(tone 60 0.6)|$(tone 900 0.3)|$(tone 1100 0.2)"

# $1 output, $2 rate, $3 layout, $4 seconds, $5 sample format, $6 channel expressions.
make() {
  ffmpeg $quiet -f lavfi -i "aevalsrc=exprs=$6:s=$2:d=$4:c=$3" -c:a truehd -strict -2 \
    -sample_fmt "$5" -f truehd "$1"
}

make stereo16.thd 48000 stereo 0.1 s16p "$stereo"
make surround24.thd 96000 5.1\(side\) 0.03 s32p "$surround"
make mono44.thd 44100 mono 0.1 s16p "$(tone 440 0.6)"
make stereo192.thd 192000 stereo 0.025 s32p "$stereo"
ffmpeg $quiet -f truehd -i stereo16.thd -c copy stereo16.mka

python3 reference.py > reference.txt
