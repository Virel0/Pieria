#!/bin/sh
# Makes the test files: short LAME-encoded streams (ffmpeg's libmp3lame) at every MPEG version
# and sample rate group, CBR and VBR, mono, stereo and joint stereo, from synthetic sources;
# and the crafted streams of crafted.py. Then records ffmpeg's decode of each in
# reference.txt (reference.py). Run from this folder.
set -e
lame() {
    # $1 name, $2 source filter, $3 rate, $4 channels, then encoder options.
    out=$1; src=$2; rate=$3; ch=$4; shift 4
    ffmpeg -v error -y -f lavfi -i "$src" -ac "$ch" -ar "$rate" -c:a libmp3lame "$@" "$out"
}
sine="sine=f=440:r=48000:d=0.6"
noise="anoisesrc=r=48000:d=0.5:a=0.25:seed=3"
chirp="aevalsrc=0.4*sin(2*PI*(60+3000*t)*t)|0.3*sin(2*PI*(90+2500*t)*t):s=48000:d=0.5"
clicks="aevalsrc=0.6*sin(2*PI*1000*t)*gt(mod(t\,0.1)\,0.095)|0.5*sin(2*PI*700*t)*gt(mod(t\,0.13)\,0.12):s=48000:d=0.6"
lame mono-44k-cbr64.mp3 "$sine" 44100 1 -b:a 64k
lame joint-44k-vbr.mp3 "$noise" 44100 2 -q:a 4
lame stereo-48k-cbr128.mp3 "$chirp" 48000 2 -b:a 128k -joint_stereo 0
lame joint-32k-cbr96.mp3 "$chirp" 32000 2 -b:a 96k
lame clicks-44k-cbr128.mp3 "$clicks" 44100 2 -b:a 128k
lame joint-22k-cbr48.mp3 "$noise" 22050 2 -b:a 48k
lame mono-24k-vbr.mp3 "$sine" 24000 1 -q:a 6
lame stereo-16k-cbr32.mp3 "$chirp" 16000 2 -b:a 32k -joint_stereo 0
lame mono-11k-cbr16.mp3 "$noise" 11025 1 -b:a 16k
lame joint-12k-cbr24.mp3 "$chirp" 12000 2 -b:a 24k
lame clicks-8k-cbr8.mp3 "$clicks" 8000 1 -b:a 8k
python3 crafted.py
python3 reference.py > reference.txt
# MPEG audio layers I and II: ffmpeg's mp2 encoder at MPEG-1 and MPEG-2 rates, mono and
# stereo, at bit rates that pick each allocation layout; then crafted_layers.py's Layer I and
# joint stereo streams, which no encoder at hand writes.
mp2() {
    out=$1; src=$2; rate=$3; ch=$4; shift 4
    ffmpeg -v error -y -f lavfi -i "$src" -ac "$ch" -ar "$rate" -c:a mp2 "$@" "$out"
}
mp2 mp2-48k-stereo-384.mp2 "$chirp" 48000 2 -b:a 384k
mp2 mp2-44k-mono-192.mp2 "$noise" 44100 1 -b:a 192k
mp2 mp2-48k-mono-48.mp2 "$clicks" 48000 1 -b:a 48k
mp2 mp2-32k-stereo-64.mp2 "$chirp" 32000 2 -b:a 64k
mp2 mp2-24k-stereo-96.mp2 "$noise" 24000 2 -b:a 96k
mp2 mp2-16k-mono-32.mp2 "$sine" 16000 1 -b:a 32k
python3 crafted_layers.py
python3 reference_layers.py > reference-layers.txt
