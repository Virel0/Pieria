#!/bin/sh
# Makes the Vorbis files the tests decode: synthetic tones, noise and clicks from ffmpeg, a second
# or less each, nothing from a real library, encoded by libvorbis's oggenc (vorbis-tools) at
# several qualities, rates and channel counts, and by ffmpeg's own experimental Vorbis encoder,
# then copied into Matroska by ffmpeg as its A_VORBIS tracks are carried. Clicks make the
# encoder switch between short and long blocks. Run it from this folder; the files are
# committed, so this is only needed to change them.
set -eu

quiet='-hide_banner -loglevel error -y'
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

# A signal of $1 channels in ffmpeg's layout $2, at $3 Hz for $4 seconds: a different pair of
# tones on each channel, a little noise, and with $5 = clicks a click every tenth of a second
# (commas in a filter's expression are escaped).
signal() {
  exprs=''
  c=0
  while [ "$c" -lt "$1" ]; do
    e="0.2*sin($((440 + 110 * c))*2*PI*t)+0.05*sin($((3001 + 7 * c))*2*PI*t)*sin(3*2*PI*t)+0.01*(random($c)*2-1)"
    if [ "${5:-}" = clicks ]; then
      e="$e+0.6*lt(mod(t+0.01*$c\\,0.1)\\,0.0015)*sin(9000*2*PI*t)"
    fi
    exprs="$exprs${exprs:+|}$e"
    c=$((c + 1))
  done
  printf 'aevalsrc=exprs=%s:c=%s:s=%s:d=%s' "$exprs" "$2" "$3" "$4"
}

# $1 name, $2 oggenc quality, then signal's arguments.
encode() {
  name=$1
  quality=$2
  shift 2
  # shellcheck disable=SC2086
  ffmpeg $quiet -f lavfi -i "$(signal "$@")" -bitexact -c:a pcm_s16le "$tmp/$name.wav"
  oggenc -Q --serial 1 -q "$quality" -o "$tmp/$name.ogg" "$tmp/$name.wav"
  # shellcheck disable=SC2086
  ffmpeg $quiet -i "$tmp/$name.ogg" -c copy -bitexact "$name.mka"
}

encode stereo-q5 5 2 stereo 44100 0.5
encode stereo-clicks 5 2 stereo 44100 0.5 clicks
encode mono-q0 0 1 mono 48000 0.5 clicks
encode stereo-q-1 -1 2 stereo 22050 0.5
encode stereo-q10 10 2 stereo 48000 0.3 clicks
encode surround-q3 3 6 5.1 48000 0.3 clicks
# ffmpeg's own encoder: stereo only, long blocks only, coupled channels.
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$(signal 2 stereo 44100 0.5)" -c:a vorbis -strict -2 -bitexact ffmpeg-native.mka

python3 reference.py > reference.txt
