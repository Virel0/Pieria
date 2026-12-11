#!/bin/sh
# Makes the test frames: raw testsrc2 video, tiny and short, and copies of it made worse with
# noise, a blur and a low-quality encode decoded back to raw; in 8-bit (yuv420p, and nv12 for
# two of them) and 10-bit (yuv420p10le, and p010 for two). Then has ffmpeg's ssim filter score
# each copy against its source, frame by frame, into reference.txt: the format, size and pair,
# then per frame `n Y U V All`. Run from this folder; needs ffmpeg with libx264.
# The audio files for the noise-to-mask ratio come last.
set -eu
q='-nostdin -hide_banner -loglevel error -y'
# testsrc2 draws even sizes only, so an odd size is scaled down from twice its size.
src() {
  ffmpeg $q -f lavfi -i "testsrc2=s=$1:r=25:d=0.12" -vf "scale=$2" -pix_fmt "$3" -f rawvideo "$4"
}
worse() { ffmpeg $q -f rawvideo -pix_fmt "$1" -s "$2" -i "$3" -vf "$4" -pix_fmt "$1" -f rawvideo "$5"; }
encode() {
  ffmpeg $q -f rawvideo -pix_fmt "$1" -s "$2" -i "$3" -c:v libx264 -preset ultrafast -crf "$4" \
    -pix_fmt "$1" -f h264 encoded.tmp
  ffmpeg $q -i encoded.tmp -pix_fmt "$1" -f rawvideo "$5"
  rm encoded.tmp
}
again() { ffmpeg $q -f rawvideo -pix_fmt "$1" -s "$2" -i "$3" -pix_fmt "$4" -f rawvideo "$5"; }

src 64x36 64:36 yuv420p source8.yuv
worse yuv420p 64x36 source8.yuv noise=alls=24:allf=t noise8.yuv
worse yuv420p 64x36 source8.yuv gblur=sigma=1.2 blur8.yuv
encode yuv420p 64x36 source8.yuv 42 encoded8.yuv
again yuv420p 64x36 source8.yuv nv12 source8.nv12
again yuv420p 64x36 encoded8.yuv nv12 encoded8.nv12

src 90x62 45:31 yuv420p odd8.yuv
worse yuv420p 45x31 odd8.yuv noise=alls=24:allf=t odd-noise8.yuv

src 64x36 64:36 yuv420p10le source10.yuv
worse yuv420p10le 64x36 source10.yuv gblur=sigma=1.2 blur10.yuv
encode yuv420p10le 64x36 source10.yuv 42 encoded10.yuv
again yuv420p10le 64x36 source10.yuv p010le source10.p010
again yuv420p10le 64x36 encoded10.yuv p010le encoded10.p010

: > reference.txt
score() {
  printf '%s %s %s %s\n' "$1" "$2" "$3" "$4" >> reference.txt
  ffmpeg -nostdin -hide_banner -loglevel error -f rawvideo -pix_fmt "$1" -s "$2" -i "$4" \
    -f rawvideo -pix_fmt "$1" -s "$2" -i "$3" -lavfi '[0][1]ssim=stats_file=-' -f null - |
    sed -E 's/^n:([0-9]+) Y:([0-9.]+) U:([0-9.]+) V:([0-9.]+) All:([0-9.]+).*/  \1 \2 \3 \4 \5/' \
    >> reference.txt
}
for d in noise8 blur8 encoded8 source8; do score yuv420p 64x36 source8.yuv $d.yuv; done
score yuv420p 45x31 odd8.yuv odd-noise8.yuv
for d in blur10 encoded10 source10; do score yuv420p10le 64x36 source10.yuv $d.yuv; done

# Audio for the noise-to-mask ratio: 60 ms of stereo at 48 kHz (a 440 Hz sine on the left,
# white noise on the right) as raw 32-bit floats; ffmpeg's AAC encoding of it at 96 kbit/s in
# ADTS, decoded back with its 1024 priming samples left in; and the source with quiet pink noise
# added to both channels. nmr-reference.txt isn't made here: it holds the scores of a separate
# 64-bit NumPy implementation of the measure, run on these files (`docs/decisions/nmr.md`).
ffmpeg $q -f lavfi -i "sine=f=440:r=48000:d=0.06" -f lavfi -i "anoisesrc=r=48000:d=0.06:a=0.1:seed=5" \
  -filter_complex '[0][1]amerge=inputs=2' -c:a pcm_f32le -f f32le nmr-source.f32
ffmpeg $q -f f32le -ar 48000 -ac 2 -i nmr-source.f32 -c:a aac -b:a 96k -f adts encoded.tmp
ffmpeg $q -i encoded.tmp -c:a pcm_f32le -f f32le nmr-aac.f32
rm encoded.tmp
ffmpeg $q -f f32le -ar 48000 -ac 2 -i nmr-source.f32 \
  -f lavfi -i "anoisesrc=r=48000:d=0.06:a=0.002:seed=6:c=pink" \
  -filter_complex '[0][1]amerge=inputs=2,pan=stereo|c0=c0+c2|c1=c1+c2' -c:a pcm_f32le -f f32le nmr-noise.f32
