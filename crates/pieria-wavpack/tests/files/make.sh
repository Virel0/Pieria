#!/bin/sh
# Makes the test files: short WavPack streams from ffmpeg's encoder (`-c:a wavpack`) at several
# compression levels, 8, 16, 24 and 32-bit integers and 32-bit floats, mono, stereo, false
# stereo and surround, standard and other sample rates, in WavPack files and Matroska, from
# synthetic sources: sines, a chirp, noise, clicks and floats ffmpeg's tone source can't make.
# Then reference.py checks ffmpeg's decode of each against its source and records it in
# reference.txt, and crafted.py crafts blocks the encoder doesn't write (crafted.txt). Run from
# this folder; needs ffmpeg.
set -eu
quiet='-hide_banner -loglevel error -y'

# $1 source WAV, $2 rate, $3 layout, $4 seconds, $5 sample format, $6 channel expressions.
wav() {
  ffmpeg $quiet -f lavfi -i "aevalsrc=exprs=$6:s=$2:d=$4:c=$3" -c:a "$5" "$1"
}
tone() { printf '%s*sin(%s*2*PI*t)' "$2" "$1"; }
chirp='0.5*sin(2*PI*(100+3000*t)*t)+0.02*random(0)|0.4*sin(2*PI*(200+2000*t)*t)'
clicks='if(lt(mod(t\,0.05)\,0.0003)\,0.9\,0)|0'
surround="$(tone 300 0.4)|$(tone 500 0.3)|$(tone 700 0.5)|$(tone 60 0.6)|$(tone 900 0.3)|$(tone 1100 0.2)"
wide="$surround|$(tone 1300 0.2)|$(tone 1500 0.2)"

wav mono8.wav 8000 mono 0.2 pcm_u8 "$(tone 440 0.6)"
wav chirp16.wav 22050 stereo 0.2 pcm_s16le "$chirp"
wav chirp24.wav 96000 stereo 0.03 pcm_s24le "$chirp"
wav chirp32.wav 192000 stereo 0.01 pcm_s32le "$(tone 1000 0.7)+0.001*random(0)|$(tone 700 0.7)"
wav float.wav 8000 stereo 0.2 pcm_f32le "$(tone 440 0.5)+0.01*random(0)|0.9*sin(2*PI*3*t)*sin(2*PI*800*t)"
wav clicks.wav 44100 stereo 0.3 pcm_s16le "$clicks"
wav surround.wav 8000 5.1 0.1 pcm_s16le "$surround"
wav wide.wav 8000 7.1\(wide\) 0.05 pcm_s16le "$wide"
wav dual.wav 11025 stereo 0.2 pcm_s16le "$(tone 440 0.5)|$(tone 440 0.5)"
wav odd.wav 12345 stereo 0.1 pcm_s16le "$(tone 440 0.5)|$(tone 441 0.3)"
# Floats the tone source can't make: negative zeros, infinities, NaNs and denormals; and whole
# multiples of a power of two, which the encoder codes without an extra bitstream.
python3 -c '
import math, struct
v = [(-0.0 if i % 7 == 0 else float("inf") if i % 101 == 0 else -float("inf") if i % 103 == 0
      else float("nan") if i % 97 == 0 else 1e-40 * (i % 13) if i % 5 == 0
      else 0.3 * math.sin(i / 10)) for i in range(1600)]
open("special.f32", "wb").write(struct.pack("<%df" % len(v), *v))
v = [math.floor(1000 * math.sin(i / 9)) / 32768 for i in range(1600)]
open("whole.f32", "wb").write(struct.pack("<%df" % len(v), *v))
'
for f in special whole; do
  ffmpeg $quiet -f f32le -ar 8000 -ac 1 -i $f.f32 -c:a pcm_f32le $f.wav
  rm $f.f32
done

ffmpeg $quiet -i mono8.wav -c:a wavpack mono8.wv
for level in 0 3 8; do
  ffmpeg $quiet -i chirp16.wav -c:a wavpack -compression_level $level stereo16-$level.wv
done
ffmpeg $quiet -i chirp24.wav -c:a wavpack stereo24.wv
ffmpeg $quiet -i chirp32.wav -c:a wavpack stereo32.wv
ffmpeg $quiet -i float.wav -c:a wavpack float.wv
ffmpeg $quiet -i special.wav -c:a wavpack float-special.wv
ffmpeg $quiet -i whole.wav -c:a wavpack float-whole.wv
ffmpeg $quiet -i clicks.wav -c:a wavpack clicks.wv
ffmpeg $quiet -i surround.wav -c:a wavpack surround.wv
ffmpeg $quiet -i wide.wav -c:a wavpack -compression_level 8 wide.wv
ffmpeg $quiet -i dual.wav -c:a wavpack -optimize_mono 1 false-stereo.wv
ffmpeg $quiet -i odd.wav -c:a wavpack odd-rate.wv
ffmpeg $quiet -i chirp16.wav -c:a wavpack stereo16.mka
ffmpeg $quiet -i surround.wav -c:a wavpack surround.mka

python3 reference.py > reference.txt
python3 crafted.py > crafted.txt
rm mono8.wav chirp16.wav chirp24.wav chirp32.wav float.wav clicks.wav surround.wav wide.wav \
  dual.wav odd.wav special.wav whole.wav
