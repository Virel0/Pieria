#!/bin/sh
# Makes the test files: short Musepack files from synthetic sounds (sines, noise and silence),
# encoded by the makers' own encoder, which writes stream version 8 only, and by sv7.py files of
# version 7 as that encoder doesn't write them. Then reference.c records what the makers' decoder
# makes of each. Run from this folder with the makers' package; needs ffmpeg and a C compiler:
#
#     sh make.sh /path/to/musepack_src_r475 /path/to/tools
#
# The package is musepack_src_r475 (https://www.musepack.net/index.php?pg=src), and the tools its
# mpcenc and mpccut, built with a C compiler from the folders of the same names, libmpcenc,
# libmpcpsy, libmpcdec and common.
set -eu
source=$1
tools=$2
rm -f ./*.mpc

# $1 name, $2 rate, $3 layout, $4 seconds, $5 channel expressions.
wav() {
  ffmpeg -hide_banner -loglevel error -y -f lavfi -i "aevalsrc=exprs=$5:s=$2:d=$4:c=$3" \
    -c:a pcm_s16le -bitexact "$1.wav"
}
# $1 name of the file, $2 that of the source; then the encoder's options.
mpc() {
  to=$1 from=$2
  shift 2
  "$tools/mpcenc" --silent --overwrite "$@" "$from.wav" "$to.mpc" > /dev/null 2>&1
}
tone() { printf '%s*sin(%s*2*PI*t)' "$2" "$1"; }
mix="$(tone '(300+9000*t)' 0.4)+0.1*random(0)|$(tone 450 0.4)+$(tone 6000 0.2)+0.02*random(1)"

wav stereo 44100 stereo 0.2 "$mix"
wav side 44100 stereo 0.15 "$(tone 900 0.6)|-$(tone 900 0.6)"
wav mono 48000 mono 0.2 "$(tone '(300+9000*t)' 0.4)+0.1*random(0)"
wav hiss 44100 stereo 0.15 "random(0)-0.5|random(1)-0.5"
wav slow 32000 stereo 0.15 "$mix"
wav odd 37800 stereo 0.15 "$mix"
mpc low stereo --quality 1
mpc noise hiss --quality 2 --pns 1
mpc standard stereo --quality 5
mpc packets stereo --quality 5 --num_frames 0
mpc best stereo --quality 10 --num_frames 1
mpc side side --quality 4
mpc mono mono --quality 5
mpc slow slow --quality 5 --no_ei --no_st
mpc odd odd --quality 6 --tag Title='A title' --tag Artist=Somebody --tag Year=2001
"$tools/mpccut" -s 2000 -e 7000 standard.mpc cut.mpc > /dev/null 2>&1
python3 sv7.py .

cc -O2 -w -fcommon -I"$source/include" -I"$source/libmpcdec" -o reference reference.c \
  "$source"/libmpcdec/*.c "$source/common/crc32.c" -lm
LC_ALL=C ./reference *.mpc > reference.txt 3> reference.f32
rm -rf reference ./*.wav __pycache__
