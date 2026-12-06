#!/bin/sh
# Makes the test files: short multichannel sources, each channel a tone of its own over noise,
# loud enough that sums pass full scale, and what ffmpeg's channel conversion makes of them with
# the options Melete uses: `-ac 2`, `-ac 1`, `-ac 6`, and its own stereo downmix through
# `aresample`. Outputs are raw little-endian samples. Run from this folder; needs ffmpeg.
set -eu
q='-nostdin -hide_banner -loglevel error -y'
tone() { printf '0.45*sin(%s*2*PI*t)+0.2*(random(%s)*2-1)' "$1" "$2"; }
exprs() { # $1 channel count
  i=0; out=''
  while [ $i -lt "$1" ]; do
    out="$out${out:+|}$(tone $((200 + 170 * i)) $i)"; i=$((i + 1))
  done
  printf '%s' "$out"
}
src() { # $1 name, $2 layout, $3 channels, $4 codec
  ffmpeg $q -f lavfi -i "aevalsrc=exprs=$(exprs $3):s=8000:d=0.05:c=$2" -c:a "$4" "$1"
}
src s16-51.wav 5.1 6 pcm_s16le
src s16-71.wav 7.1 8 pcm_s16le
src s16-40.wav 4.0 4 pcm_s16le
src s24-51.wav 5.1 6 pcm_s24le
src f32-51.wav 5.1 6 pcm_f32le
src f32-61.wav 6.1 7 pcm_f32le
src f32-71.wav 7.1 8 pcm_f32le

melete='aresample=ochl=stereo:clev=1:slev=0.707:lfe_mix_level=0.316:rematrix_maxval=1'
ffmpeg $q -i s16-51.wav -ac 2 -f s16le s16-51.ac2
ffmpeg $q -i s16-71.wav -ac 2 -f s16le s16-71.ac2
ffmpeg $q -i s16-40.wav -ac 2 -f s16le s16-40.ac2
ffmpeg $q -i s16-71.wav -ac 6 -f s16le s16-71.ac6
ffmpeg $q -i s24-51.wav -ac 2 -f s32le s24-51.ac2
ffmpeg $q -i f32-51.wav -ac 2 -f f32le f32-51.ac2
ffmpeg $q -i f32-61.wav -ac 2 -f s32le f32-61.ac2s32
ffmpeg $q -i s16-51.wav -ac 1 -f f32le s16-51.ac1
ffmpeg $q -i f32-71.wav -ac 1 -f f32le f32-71.ac1
ffmpeg $q -i f32-51.wav -af "$melete" -f f32le f32-51.melete
ffmpeg $q -i f32-71.wav -af "$melete" -f f32le f32-71.melete
# The 5.1 with the side pair ffmpeg folds layouts AC-3 lacks into, when encoding E-AC-3.
ffmpeg $q -i f32-71.wav -af 'aresample=ochl=5.1(side)' -f f32le f32-71.side51
ffmpeg $q -i f32-61.wav -af 'aresample=ochl=5.1(side)' -f f32le f32-61.side51
