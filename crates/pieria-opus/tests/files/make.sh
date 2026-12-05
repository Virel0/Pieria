#!/bin/sh
# Makes the Opus files the tests decode, with ffmpeg's libopus encoder run as a black box on
# tones with a little noise, a fifth of a second, nothing from a real library; then
# reference.txt, ffmpeg's libopus decode of each file, sampled, which the tests compare with
# theirs. Run it from this folder; the files are committed, so this is only needed to change
# them.
set -eu

quiet='-hide_banner -loglevel error -y'

# A signal of $1 channels in ffmpeg's layout $2: a pair of tones on each channel, different
# on each, and quiet noise.
signal() {
  exprs=''
  c=0
  while [ "$c" -lt "$1" ]; do
    exprs="$exprs${exprs:+|}0.25*sin($((330 + 220 * c))*2*PI*t)+0.08*sin($((5101 + 2300 * c))*2*PI*t)+0.02*(random($c)*2-1)"
    c=$((c + 1))
  done
  printf 'aevalsrc=exprs=%s:c=%s:s=48000:d=0.2' "$exprs" "$2"
}

# $1 file, $2 channels, $3 layout, then encoder options.
encode() {
  out=$1 n=$2 layout=$3
  shift 3
  # shellcheck disable=SC2086
  ffmpeg $quiet -f lavfi -i "$(signal "$n" "$layout")" -c:a libopus "$@" -bitexact "$out"
}

# CELT only (the low-delay application): every frame size, mono and stereo, and the
# narrowband and wideband CELT a cutoff gives.
encode celt-stereo.mkv 2 stereo -application lowdelay -b:a 128k
encode celt-mono.mp4 1 mono -application lowdelay -b:a 64k -frame_duration 10
encode celt-2.5ms.mkv 2 stereo -application lowdelay -b:a 96k -frame_duration 2.5
encode celt-5ms.mp4 2 stereo -application lowdelay -b:a 64k -frame_duration 5
encode celt-60ms.mkv 2 stereo -application lowdelay -b:a 48k -frame_duration 60
encode celt-narrow.mkv 1 mono -application lowdelay -b:a 32k -cutoff 4000 -vbr off
# SILK (the VoIP application at low rates): narrow, medium and wideband, mono and stereo, 10,
# 20, 40 and 60 ms; then hybrid, SILK with CELT above 8 kHz, in super-wide and fullband.
encode silk-nb.mkv 1 mono -application voip -b:a 8k
encode silk-mb.mp4 1 mono -application voip -b:a 12k -cutoff 6000 -frame_duration 10
encode silk-wb-stereo.mkv 2 stereo -application voip -b:a 24k -cutoff 8000
encode silk-wb-60ms.mkv 1 mono -application voip -b:a 16k -cutoff 8000 -frame_duration 60
encode silk-wb-40ms.mp4 2 stereo -application voip -b:a 20k -cutoff 8000 -frame_duration 40
encode hybrid-swb.mkv 1 mono -application voip -b:a 20k -cutoff 12000
encode hybrid-fb-stereo.mp4 2 stereo -application voip -b:a 32k
encode hybrid-10ms.mkv 2 stereo -application voip -b:a 32k -frame_duration 10

# Surround: mapping family 1, two coupled streams and two mono ones for 5.1, in both
# containers.
encode celt-5.1.mkv 6 5.1 -application lowdelay -b:a 256k
encode celt-5.1.mp4 6 5.1 -application lowdelay -b:a 192k -frame_duration 10

# The same stream copied into MP4, to check both containers give the same packets. ffmpeg's
# copy keeps no edit list, so its decode isn't a reference: the name keeps it out of those.
ffmpeg $quiet -i celt-stereo.mkv -c copy -bitexact -f mp4 celt-stereo-copy.m4a

python3 reference.py . > reference.txt
