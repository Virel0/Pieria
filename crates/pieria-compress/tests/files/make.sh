#!/bin/sh
# Makes the test files: a stereo source of tones and noise whose loudness steps between quiet,
# medium and loud every 0.15 s, and what ffmpeg's `acompressor` makes of it with Melete's
# dialogue settings and with its defaults, as raw little-endian floats. Run from this folder;
# needs ffmpeg.
set -eu
q='-nostdin -hide_banner -loglevel error -y'
env='(0.05+0.85*eq(mod(floor(t/0.15)\,3)\,0)+0.25*eq(mod(floor(t/0.15)\,3)\,2))'
ffmpeg $q -f lavfi -i "aevalsrc=exprs=$env*(0.7*sin(330*2*PI*t)+0.3*(random(0)*2-1))|$env*(0.6*sin(550*2*PI*t)+0.4*(random(1)*2-1)):s=8000:d=0.45" \
  -f f32le source.f32
ffmpeg $q -f f32le -ar 8000 -ac 2 -i source.f32 \
  -af acompressor=threshold=0.063:ratio=3:attack=10:release=250:makeup=2 -f f32le dialogue.f32
ffmpeg $q -f f32le -ar 8000 -ac 2 -i source.f32 -af acompressor -f f32le default.f32
