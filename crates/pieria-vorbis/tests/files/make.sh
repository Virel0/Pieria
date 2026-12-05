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

# $1 name, $2 oggenc quality, $3 serial number, then signal's arguments: an Ogg file in $tmp.
ogg() {
  name=$1
  quality=$2
  serial=$3
  shift 3
  # shellcheck disable=SC2086
  ffmpeg $quiet -f lavfi -i "$(signal "$@")" -bitexact -c:a pcm_s16le "$tmp/$name.wav"
  oggenc -Q --serial "$serial" -q "$quality" -o "$tmp/$name.ogg" "$tmp/$name.wav"
}

# The same, copied into Matroska.
encode() {
  name=$1
  quality=$2
  shift 2
  ogg "$name" "$quality" 1 "$@"
  # shellcheck disable=SC2086
  ffmpeg $quiet -i "$tmp/$name.ogg" -c copy -bitexact "$name.mka"
}

encode stereo-q5 5 2 stereo 44100 0.5
encode stereo-clicks 5 2 stereo 44100 0.5 clicks
encode mono-q0 0 1 mono 48000 0.5 clicks
encode stereo-q-1 -1 2 stereo 22050 0.5
encode stereo-q10 10 2 stereo 48000 0.3 clicks
encode surround-q3 3 6 5.1 48000 0.3 clicks
# Ogg as oggenc writes it: stereo with clicks, and 5.1.
cp "$tmp/stereo-clicks.ogg" "$tmp/surround-q3.ogg" .
# Two links one after another, the second under another serial number and at another rate.
ogg link-1 4 21 2 stereo 44100 0.3
ogg link-2 2 22 1 mono 32000 0.2 clicks
cat "$tmp/link-1.ogg" "$tmp/link-2.ogg" > chained.ogg
# A Vorbis stream beside an Opus one.
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$(signal 1 mono 48000 0.3)" -c:a libopus -bitexact "$tmp/beside.opus"
# shellcheck disable=SC2086
ffmpeg $quiet -i "$tmp/beside.opus" -i "$tmp/link-1.ogg" -map 0 -map 1 -c copy -bitexact grouped.ogg
# ffmpeg's own encoder: stereo only, long blocks only, coupled channels.
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$(signal 2 stereo 44100 0.5)" -c:a vorbis -strict -2 -bitexact ffmpeg-native.mka

python3 reference.py > reference.txt
python3 reference.py "$tmp/link-1.ogg=chained.ogg#1" "$tmp/link-2.ogg=chained.ogg#2" >> reference.txt
