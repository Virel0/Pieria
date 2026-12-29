#!/bin/sh
# Makes the test files: short Monkey's Audio files from synthetic sounds (sines, noise, clicks and
# silence), encoded by the maker's own encoder at every level, in 8, 16, 24 and 32-bit integers
# and 32-bit floats, of one to 24 channels, with and without tags; and by crafted.py the older
# kinds that encoder no longer writes. Then reference.py checks the maker's decode of each, and
# ffmpeg's of those it takes, against the source, and records the samples in reference.txt. Run
# from this folder with the maker's console tool; needs ffmpeg:
#
#     sh make.sh /path/to/mac
#
# The tool is Source/Console of Monkey's Audio's SDK (https://monkeysaudio.com/developers.html),
# version 13.74, built with a C++ compiler from Source/Console, Source/MACLib and Source/Shared.
set -eu
mac=$1

# $1 name, $2 rate, $3 layout, $4 seconds, $5 sample format, $6 channel expressions.
wav() {
  ffmpeg -hide_banner -loglevel error -y -f lavfi -i "aevalsrc=exprs=$6:s=$2:d=$4:c=$3" \
    -c:a "$5" -bitexact "$1.wav"
}
# $1 name of the source and the file, $2 level.
ape() {
  cp "$1.wav" "$1-$2.wav"
  "$mac" "$1.wav" "$1-$2.ape" "-c${2}000" > /dev/null 2>&1
}
tone() { printf '%s*sin(%s*2*PI*t)' "$2" "$1"; }
noisy="$(tone 440 0.5)+0.05*random(0)|$(tone 450 0.4)+0.03*random(1)"
six="$(tone 300 0.4)|$(tone 500 0.3)|$(tone 700 0.5)|$(tone 60 0.6)|$(tone 900 0.3)|$(tone 1100 0.2)"

# Noise at full scale, which makes the encoder's sums overflow.
full='2*random(0)-1|2*random(1)-1'

wav stereo16 44100 stereo 0.05 pcm_s16le "$noisy"
wav stereo24 96000 stereo 0.02 pcm_s24le "$noisy"
wav stereo32 48000 stereo 0.02 pcm_s32le "$noisy"
wav float 48000 stereo 0.02 pcm_f32le "$noisy"
for level in 1 2 3 4 5; do
  for source in stereo16 stereo24 stereo32; do ape $source $level; done
done
ape float 2

wav mono8 8000 mono 0.1 pcm_u8 "$(tone 440 0.6)"
wav mono16 22050 mono 0.05 pcm_s16le "$(tone 440 0.6)+0.01*random(0)"
wav stereo8 11025 stereo 0.1 pcm_u8 "$noisy"
wav loud24 48000 stereo 0.02 pcm_s24le "$full"
wav loud32 48000 stereo 0.02 pcm_s32le "$full"
wav silent 44100 stereo 0.05 pcm_s16le '0|0'
wav silent-mono8 8000 mono 0.05 pcm_u8 '0'
wav same 44100 stereo 0.05 pcm_s16le "$(tone 440 0.5)|$(tone 440 0.5)"
for source in mono8 mono16 stereo8 loud24 loud32 silent silent-mono8 same; do ape $source 2; done

wav three 48000 2.1 0.02 pcm_s16le "$(tone 300 0.4)|$(tone 500 0.3)|$(tone 60 0.5)"
wav four 48000 quad 0.02 pcm_s24le "$(tone 300 0.4)|$(tone 500 0.3)|$(tone 700 0.5)|$(tone 60 0.5)"
wav five 48000 5.0 0.02 pcm_s16le "$(tone 300 0.4)|$(tone 500 0.3)|$(tone 700 0.5)|$noisy"
wav six 48000 5.1 0.02 pcm_s16le "$six"
wav six8 48000 5.1 0.02 pcm_u8 "$six"
wav six32 48000 5.1 0.02 pcm_s32le "$six"
wav seven 48000 6.1 0.02 pcm_s24le "$six|$(tone 1300 0.2)"
wav eight 48000 7.1 0.02 pcm_s16le "$six|$(tone 1300 0.2)|$(tone 1500 0.2)"
wav many 48000 22.2 0.005 pcm_s16le "$six|$six|$six|$six"
for source in three four five six six8 six32 seven eight many; do ape $source 2; done

# A file with an APEv2 tag after its sound, and one with an ID3v2 tag before it, followed by
# zeros its size doesn't count, and an ID3v1 tag at the end, which ffmpeg doesn't open.
cp stereo16.wav tagged.wav
"$mac" tagged.wav tagged.ape -c2000 \
  -t "Artist=An Artist|Album=An Album|Title=A Title|Track=3/9|Year=2003|Genre=Test" > /dev/null 2>&1
cp stereo16.wav wrapped.wav
python3 -c '
tag = b"ID3\x04\0\0\0\0\0\x15TIT2\0\0\0\x0b\0\0\0Some title" + bytes(100)
last = b"TAG" + b"Some title".ljust(30, b"\0") + bytes(94) + b"\xff"
open("wrapped.ape", "wb").write(tag + open("stereo16-1.ape", "rb").read() + last)
'

python3 crafted.py
python3 reference.py "$mac" > reference.txt
rm -- *.wav
