#!/bin/sh
# Makes the test files: short sources whose sound stops and starts, with stretches of digital
# silence, of quiet noise and of a quiet tone around ffmpeg's levels, in 16-bit WAV, 24-bit FLAC
# and float WAV; then has ffmpeg's silencedetect report each with two settings, into
# reference.txt: the file, the settings, then each silence's start and end in seconds. Run from
# this folder; needs ffmpeg.
set -eu
q='-nostdin -hide_banner -loglevel error -y'
# Loud, digital silence, quiet noise at -66 dB, loud, a tone at -40 dB, loud, silence to the end.
mono='if(lt(t\,0.15)\,0.4*sin(440*2*PI*t)\,if(lt(t\,0.45)\,0\,if(lt(t\,0.65)\,0.0005*(random(0)*2-1)\,if(lt(t\,0.75)\,0.4*sin(440*2*PI*t)\,if(lt(t\,0.95)\,0.01*sin(300*2*PI*t)\,if(lt(t\,1.05)\,0.5*sin(500*2*PI*t)\,0))))))'
# Stereo: the right channel goes on playing while the left falls silent.
right='if(lt(t\,0.6)\,0.3*sin(660*2*PI*t)\,0)'
ffmpeg $q -f lavfi -i "aevalsrc=exprs=$mono:s=4000:d=1.3" -c:a pcm_s16le s16.wav
ffmpeg $q -f lavfi -i "aevalsrc=exprs=$mono|$right:s=4000:d=1.3" -c:a flac -sample_fmt s32 \
  -bits_per_raw_sample 24 s24.flac
ffmpeg $q -f lavfi -i "aevalsrc=exprs=$mono:s=4000:d=1.3" -c:a pcm_f32le f32.wav

: > reference.txt
for f in s16.wav s24.flac f32.wav; do
  for opts in 'n=-60dB:d=0.12' 'n=-30dB:d=0.05'; do
    printf '%s %s' "$f" "$opts" >> reference.txt
    ffmpeg -nostdin -hide_banner -loglevel info -i "$f" -af "silencedetect=$opts" -f null - 2>&1 |
      sed -nE 's/.*silence_(start|end): ([0-9.e-]+).*/ \2/p' | tr -d '\n' >> reference.txt
    echo >> reference.txt
  done
done
