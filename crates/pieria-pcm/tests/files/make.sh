#!/bin/sh
# Makes the PCM files the tests read, with ffmpeg's WAV and AIFF writers run as a black box:
# tones with a little noise, a hundredth of a second, nothing from a real library. Beside them,
# expected.txt gives each file's samples per channel and the MD5 of ffmpeg's own decode of it,
# as interleaved 32-bit little-endian integers (`-f s32le`, each sample shifted up to fill 32
# bits) or floats (`-f f32le`), which the tests check Pieria's decode against byte for byte.
# Run it from this folder; the files are committed, so this is only needed to change them.
set -eu

quiet='-hide_banner -loglevel error -y'

# A signal of $1 channels in ffmpeg's layout $2, at $3 Hz: a different pair of tones on each
# channel, near full scale so every bit is used, with noise in the lowest bits.
signal() {
  exprs=''
  c=0
  while [ "$c" -lt "$1" ]; do
    exprs="$exprs${exprs:+|}0.6*sin($((440 + 110 * c))*2*PI*t)+0.3*sin($((3001 + 7 * c))*2*PI*t)+0.002*(random($c)*2-1)"
    c=$((c + 1))
  done
  printf 'aevalsrc=exprs=%s:c=%s:s=%s:d=0.01' "$exprs" "$2" "$3"
}

# make NAME CHANNELS LAYOUT RATE CODEC [FFMPEG OPTIONS...]
make() {
  name=$1 channels=$2 layout=$3 rate=$4 codec=$5
  shift 5
  # shellcheck disable=SC2086
  ffmpeg $quiet -f lavfi -i "$(signal "$channels" "$layout" "$rate")" -bitexact -c:a "$codec" \
    "$@" "$name"
}

make s16.wav 2 stereo 44100 pcm_s16le
make u8.wav 1 mono 22050 pcm_u8
make s24.wav 2 stereo 96000 pcm_s24le
make s32.wav 2 stereo 48000 pcm_s32le
make f32.wav 2 stereo 48000 pcm_f32le
make f64.wav 1 mono 22050 pcm_f64le
# More than two channels make ffmpeg write WAVEFORMATEXTENSIBLE with a channel mask.
make surround.wav 6 5.1 48000 pcm_s16le
make surround-s24.wav 6 '5.1(side)' 48000 pcm_s24le
make surround-f32.wav 8 7.1 48000 pcm_f32le
# RF64 with its ds64 chunk; a bext chunk and an INFO list before the data. Odd frame counts
# of 8-bit mono leave a pad byte after the data.
make rf64.wav 2 stereo 48000 pcm_s16le -rf64 always
make bext.wav 2 stereo 44100 pcm_s16le -write_bext 1 -metadata title=tone
# AIFF, and AIFF-C for what AIFF can't hold.
make s16.aiff 2 stereo 44100 pcm_s16be
make s8.aiff 1 mono 22050 pcm_s8
make s24.aiff 2 stereo 96000 pcm_s24be
make s32.aiff 3 3.0 48000 pcm_s32be
make sowt.aifc 2 stereo 44100 pcm_s16le -f aiff
make fl32.aifc 2 stereo 48000 pcm_f32be -f aiff
make fl64.aifc 1 mono 32000 pcm_f64be -f aiff

: > expected.txt
if command -v md5sum > /dev/null; then hash=md5sum; else hash='md5 -r'; fi
for f in *.wav *.aiff *.aifc; do
  case $(ffprobe -v error -select_streams a:0 -show_entries stream=codec_name -of csv=p=0 "$f") in
    pcm_f*) format=f32le ;;
    *) format=s32le ;;
  esac
  # shellcheck disable=SC2086
  sum=$(ffmpeg $quiet -i "$f" -f "$format" - | $hash | cut -d' ' -f1)
  frames=$(ffprobe -v error -select_streams a:0 -show_entries stream=duration_ts -of csv=p=0 "$f")
  echo "$f $format $frames $sum" >> expected.txt
done
