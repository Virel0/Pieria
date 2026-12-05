#!/bin/sh
# Makes the files the loudness tests decode and measure, from ffmpeg's tone sources run as a
# black box, nothing from a real library; then reference.txt, what ffmpeg's ebur128 filter
# measured in each, which the tests compare with theirs. Run it from this folder; the files are
# committed, so this is only needed to change them.
#
# Each signal swells and fades, so its loudness range isn't 0, and stays loud enough that
# ffmpeg's peaks, which it prints as fractions of full scale to three decimals, are exact to
# about 0.01 dB.
set -eu

quiet='-hide_banner -loglevel error -y'

# A tone at $1 Hz and $2 of full scale, swelling with a period of $3 s, faded in over 50 ms
# (the comma escaped for the filter graph).
swell() {
  printf 'min(1\\,t*20)*%s*sin(%s*2*PI*t)*(0.6+0.4*sin(2*PI*t/%s))' "$2" "$1" "$3"
}

# Mono FLAC at 8 kHz: 3.6 s, long enough for a loudness range.
ffmpeg $quiet -f lavfi -i "aevalsrc=exprs=$(swell 440 0.7 1.5):s=8000:d=3.6" \
  -c:a flac -sample_fmt s16 -compression_level 12 swell.flac
# Mono 32-bit float WAV at 8 kHz, 0.6 s: loudness and peaks only.
ffmpeg $quiet -f lavfi -i "aevalsrc=exprs=$(swell 1000 0.9 0.5):s=8000:d=0.6" \
  -c:a pcm_f32le float.wav
# 5.1 AC-3 at 48 kHz, 1 s: each channel weighed by its place, the LFE left out.
ffmpeg $quiet -f lavfi -i "aevalsrc=exprs=$(swell 300 0.5 1)|$(swell 500 0.4 1)|$(swell 700 0.6 1)|$(swell 60 0.8 1)|$(swell 900 0.3 1)|$(swell 1100 0.3 1):c=5.1(side):s=48000:d=1" \
  -c:a ac3 -b:a 192k -bitexact surround.ac3

# One line per file: its name, then ffmpeg's integrated loudness (LUFS), loudness range (LU),
# true peak and sample peak (fractions of full scale), from the filter's last metadata.
: > reference.txt
for file in swell.flac float.wav surround.ac3; do
  ffmpeg -hide_banner -nostats -loglevel error -i "$file" \
    -af 'ebur128=peak=true+sample:metadata=1,ametadata=print:file=-' -f null - |
    awk -v file="$file" -F= '
      /^lavfi.r128.I=/ { i = $2 }
      /^lavfi.r128.LRA=/ { lra = $2 }
      /^lavfi.r128.true_peak=/ { tp = $2 }
      /^lavfi.r128.sample_peak=/ { sp = $2 }
      END { print file, i, lra, tp, sp }' >> reference.txt
done
