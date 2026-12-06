#!/bin/sh
# Makes the test files: short ALAC streams from ffmpeg's encoder (`-c:a alac`), Apple's through
# ffmpeg (`-c:a alac_at`) and Apple's own (`afconvert -d alac`), at every bit depth they make,
# 1 to 8 channels, from synthetic sources: sines, noise, a chirp and clicks. Then reference.py
# checks each against its source, ffmpeg's decoder and Apple's, and records what they decoded
# in reference.txt. Run from this folder; needs ffmpeg and afconvert.
set -eu
quiet='-hide_banner -loglevel error -y'

# $1 source WAV, $2 rate, $3 layout, $4 seconds, $5 sample format, $6 channel expressions.
wav() {
  ffmpeg $quiet -f lavfi -i "aevalsrc=exprs=$6:s=$2:d=$4:c=$3" -c:a "$5" "$1"
}
tone() { printf '%s*sin(%s*2*PI*t)' "$2" "$1"; }
chirp='0.5*sin(2*PI*(100+3000*t)*t)|0.4*sin(2*PI*(200+2000*t)*t)'
clicks='if(lt(mod(t\,0.02)\,0.0003)\,0.9\,0)'
noise='random(0)*2-1|0.6*sin(1500*2*PI*t)+0.3*random(1)'
surround="$(tone 300 0.4)|$(tone 500 0.3)|$(tone 700 0.5)|$(tone 60 0.6)|$(tone 900 0.3)|$(tone 1100 0.2)"
wide="$surround|$(tone 1300 0.2)|$(tone 1500 0.2)"

wav sine.wav 44100 mono 0.1 pcm_s16le "$(tone 440 0.6)"
wav chirp24.wav 96000 stereo 0.025 pcm_s24le "$chirp"
wav noise.wav 8000 stereo 0.1 pcm_s16le "$noise"
wav surround.wav 8000 5.1 0.1 pcm_s16le "$surround"
wav clicks.wav 8000 mono 0.2 pcm_s16le "$clicks"
wav chirp16.wav 22050 stereo 0.1 pcm_s16le "$chirp"
wav chirp32.wav 192000 stereo 0.01 pcm_s32le "$chirp"
wav wide.wav 8000 7.1\(wide\) 0.1 pcm_s16le "$wide"
# 20 significant bits in 32-bit samples, so Apple's 20-bit encoding keeps them all.
python3 -c '
import math, struct, wave
w = wave.open("chirp20.wav", "wb")
w.setnchannels(2); w.setsampwidth(4); w.setframerate(48000)
n = 2400
w.writeframes(b"".join(struct.pack("<ii", int(4e5 * math.sin(i * i / 9e3)) << 12,
                                   int(3e5 * math.sin(i / 7)) << 12) for i in range(n)))
'

ffmpeg $quiet -i sine.wav -c:a alac ff-mono16.m4a
ffmpeg $quiet -i chirp24.wav -c:a alac ff-stereo24.m4a
# Compression level 0 writes every frame whole ("escaped").
ffmpeg $quiet -i noise.wav -c:a alac -compression_level 0 ff-escaped.m4a
ffmpeg $quiet -i surround.wav -c:a alac ff-surround.m4a
ffmpeg $quiet -i chirp16.wav -c:a alac ff.mka
ffmpeg $quiet -i chirp16.wav -c:a alac_at at-stereo16.m4a
afconvert -f m4af -d alac clicks.wav af-clicks.m4a
afconvert -f m4af -d alac/2 chirp20.wav af-stereo20.m4a
afconvert -f m4af -d alac chirp24.wav af-stereo24.m4a
afconvert -f m4af -d alac chirp32.wav af-stereo32.m4a
afconvert -f m4af -d alac surround.wav af-surround.m4a
# Apple's encoder drops the back pair of 7.1 (wide) from a WAV; ffmpeg's keeps every channel.
ffmpeg $quiet -i wide.wav -c:a alac ff-wide.m4a
afconvert -f m4af -d 'alac#352' chirp16.wav af-frames352.m4a

python3 reference.py > reference.txt
rm sine.wav chirp24.wav noise.wav surround.wav clicks.wav chirp16.wav chirp20.wav chirp32.wav \
  wide.wav
