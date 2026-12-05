#!/bin/sh
# Makes the FLAC streams the tests decode, with ffmpeg's FLAC encoder run as a black box: tones
# with a little noise, a twentieth of a second or less, nothing from a real library. Each
# stream's STREAMINFO carries the MD5 of the audio the encoder was given, which is what the
# tests check the decoded audio against. Run it from this folder; the files are committed, so
# this is only needed to change them.
set -eu

# -bitexact after the input, so it applies to the output: no version strings or random IDs.
quiet='-hide_banner -loglevel error -y'

# A signal of $1 channels in ffmpeg's layout $2, at $3 Hz for $4 seconds: a different pair of
# tones on each channel, quiet, with noise in the lowest bits.
signal() {
  exprs=''
  c=0
  while [ "$c" -lt "$1" ]; do
    exprs="$exprs${exprs:+|}0.05*sin($((440 + 110 * c))*2*PI*t)+0.015*sin($((3001 + 7 * c))*2*PI*t)+0.002*(random($c)*2-1)"
    c=$((c + 1))
  done
  printf 'aevalsrc=exprs=%s:c=%s:s=%s:d=%s' "$exprs" "$2" "$3" "$4"
}
stereo=$(signal 2 stereo 44100 0.05)

# FLAC in Matroska and MP4; and in Matroska, the highest order ffmpeg writes, whose partitions
# leave the first empty.
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$stereo" -bitexact -c:a flac -sample_fmt s16 stereo.mkv
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$stereo" -bitexact -c:a flac -sample_fmt s16 -compression_level 12 \
  -min_partition_order 8 -max_partition_order 8 -lpc_type cholesky -min_prediction_order 32 \
  -max_prediction_order 32 order-32.mkv
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$(signal 6 5.1 48000 0.02)" -bitexact -c:a flac -sample_fmt s32 \
  -bits_per_raw_sample 24 surround.mp4
