#!/bin/sh
# Makes the FLAC files the tests decode, with ffmpeg's FLAC encoder run as a black box, libFLAC's
# `flac` where it's installed, and craft.py for what neither writes: tones with a little noise,
# a twentieth of a second or less, nothing from a real library. Each file's STREAMINFO carries
# the MD5 of the audio the encoder was given, which is what the tests check the decoded audio
# against. Run it from this folder; the files are committed, so this is only needed to change
# them.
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

# ffmpeg's compression levels 0 to 12: fixed predictors at 0 to 2, linear predictors of rising
# order above, with stereo decorrelation chosen per frame.
for level in 0 1 2 3 4 5 6 7 8 9 10 11 12; do
  # shellcheck disable=SC2086
  ffmpeg $quiet -f lavfi -i "$stereo" -bitexact -c:a flac -sample_fmt s16 -compression_level "$level" \
    "level-$level.flac"
done
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$stereo" -bitexact -c:a flac -sample_fmt s16 -compression_level 8 \
  -exact_rice_parameters 1 exact-rice.flac
# Each stereo coding on its own, and the most partitions and the highest order ffmpeg writes.
for mode in indep left_side right_side mid_side; do
  # shellcheck disable=SC2086
  ffmpeg $quiet -f lavfi -i "$stereo" -bitexact -c:a flac -sample_fmt s16 -ch_mode "$mode" \
    "stereo-$mode.flac"
done
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$stereo" -bitexact -c:a flac -sample_fmt s16 -compression_level 12 \
  -min_partition_order 8 -max_partition_order 8 -lpc_type cholesky -min_prediction_order 32 \
  -max_prediction_order 32 order-32.flac
# An uncommon block size, in 16 bits.
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$stereo" -bitexact -c:a flac -sample_fmt s16 -frame_size 1000 block-1000.flac

# 24 bits, and 32, which ffmpeg writes only as experimental.
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$stereo" -bitexact -c:a flac -sample_fmt s32 -bits_per_raw_sample 24 bits-24.flac
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$stereo" -bitexact -c:a flac -sample_fmt s32 -strict experimental bits-32.flac

# One to eight channels, in FLAC's orders (RFC 9639, 9.1.3).
for layout in 1:mono 3:3.0 4:quad 5:5.0 6:5.1 7:6.1 8:7.1; do
  n=${layout%%:*}
  # shellcheck disable=SC2086
  ffmpeg $quiet -f lavfi -i "$(signal "$n" "${layout#*:}" 48000 0.02)" -bitexact -c:a flac -sample_fmt s16 \
    "channels-$n.flac"
done

# Sample rates: every one with a code of its own, then one in kHz, one in Hz and one in tens of Hz.
for rate in 8000 16000 22050 24000 32000 48000 88200 96000 176400 192000 12000 11025 37800; do
  # shellcheck disable=SC2086
  ffmpeg $quiet -f lavfi -i "$(signal 1 mono "$rate" 0.01)" -bitexact -c:a flac -sample_fmt s16 \
    "rate-$rate.flac"
done

# Silence, as constant subframes.
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i anullsrc=r=44100:cl=stereo -bitexact -t 0.05 -c:a flac -sample_fmt s16 silent.flac

# What craft.py makes: a variable block size stream joined from three encodes of consecutive
# stretches with block sizes 1152, 576 and 88; and escaped partitions with 5-bit parameters.
work="$(mktemp -d)"
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$(signal 2 stereo 44100 0.1)" -bitexact -c:a pcm_s16le "$work/stereo.wav"
pairs=''
for part in 0:2304:1152 2304:4032:576 4032:4120:88; do
  from=${part%%:*}
  rest=${part#*:}
  to=${rest%%:*}
  size=${rest#*:}
  # shellcheck disable=SC2086
  ffmpeg $quiet -i "$work/stereo.wav" -bitexact -af "atrim=start_sample=$from:end_sample=$to" \
    -c:a flac -frame_size "$size" "$work/$from.flac"
  # shellcheck disable=SC2086
  ffmpeg $quiet -i "$work/stereo.wav" -bitexact -af "atrim=start_sample=$from:end_sample=$to" \
    -f s16le "$work/$from.pcm"
  pairs="$pairs $work/$from.flac=$work/$from.pcm"
done
# shellcheck disable=SC2086
python3 craft.py variable variable.flac $pairs
python3 craft.py escaped escaped.flac "$work/stereo.wav"

# libFLAC's encoder, where it's installed: 4 bits (a depth only STREAMINFO gives), 12 and 20
# bits, 32-bit stereo, a single sample, and a block of 65535 samples.
if command -v flac > /dev/null; then
  python3 craft.py wav "$work/4.wav" 4 2 44100 2205
  flac -s -f --lax -o bits-4.flac "$work/4.wav"
  for bits in 12 20; do
    python3 craft.py wav "$work/$bits.wav" "$bits" 2 44100 2205
    flac -s -f -o "bits-$bits.flac" "$work/$bits.wav"
  done
  python3 craft.py wav "$work/32.wav" 32 2 44100 2205
  flac -s -f -o bits-32-libflac.flac "$work/32.wav"
  python3 craft.py wav "$work/one.wav" 16 2 44100 1
  flac -s -f -o one-sample.flac "$work/one.wav"
  python3 craft.py wav "$work/long.wav" 4 1 8000 65535
  flac -s -f --lax -b 65535 -l 32 -o block-65535.flac "$work/long.wav"
fi
# Every file but one without the encoders' 8 KiB of padding, which only that one needs to test.
for f in *.flac; do
  if [ "$f" != level-5.flac ]; then
    python3 craft.py unpad "$f"
  fi
done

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
rm -r "$work"
