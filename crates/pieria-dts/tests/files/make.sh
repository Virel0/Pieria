#!/bin/sh
# Makes the DTS files the tests decode, with ffmpeg's DTS encoder (`dca`, which writes the core
# only) run as a black box on tones with a little noise, a tenth of a second, nothing from a
# real library, and with the crate's own frame writer; then reference.txt, ffmpeg's decode of
# each file, which the tests compare with theirs. Run it from this folder; the files are committed, so this is only needed to change
# them.
set -eu

quiet='-hide_banner -loglevel error -y'

# A signal of $1 channels in ffmpeg's layout $2, at $3 Hz: a different pair of tones on each
# channel, and quiet noise, so that every quantizer is used; the LFE channel, fourth in
# ffmpeg's 5.1, gets a low tone.
signal() {
  exprs=''
  c=0
  while [ "$c" -lt "$1" ]; do
    if [ "$1" -eq 6 ] && [ "$c" -eq 3 ]; then
      exprs="$exprs${exprs:+|}0.3*sin(50*2*PI*t)+0.01*(random($c)*2-1)"
    else
      exprs="$exprs${exprs:+|}0.2*sin($((440 + 110 * c))*2*PI*t)+0.05*sin($((3001 + 1700 * c))*2*PI*t)+0.01*(random($c)*2-1)"
    fi
    c=$((c + 1))
  done
  printf 'aevalsrc=exprs=%s:c=%s:s=%s:d=0.1' "$exprs" "$2" "$3"
}

# $1 file, $2 channels, $3 layout, $4 rate, $5 bit rate, then encoder options.
encode() {
  out=$1 n=$2 layout=$3 rate=$4 bits=$5
  shift 5
  # shellcheck disable=SC2086
  ffmpeg $quiet -f lavfi -i "$(signal "$n" "$layout" "$rate")" -bitexact -c:a dca -strict -2 \
    -b:a "$bits" "$@" "$out"
}

# Every layout the encoder takes, the three sample rates, from 320 to 1509 kbit/s (the encoder
# rounds the rate up to a code of table 5-7).
encode mono.dts 1 mono 48000 320k
encode stereo-44k.dts 2 stereo 44100 320k
encode stereo-48k.dts 2 stereo 48000 768k
encode stereo-32k.dts 2 stereo 32000 512k
encode quad.dts 4 'quad(side)' 48000 640k
encode 5.0.dts 5 '5.0(side)' 48000 768k
encode 5.1-768.dts 6 '5.1(side)' 48000 768k
encode 5.1-44k.dts 6 '5.1(side)' 44100 1509k
encode 5.1-1509.dts 6 '5.1(side)' 48000 1509k
# ADPCM prediction, which the encoder uses only when asked.
encode adpcm.dts 2 stereo 48000 768k -dca_adpcm 1

# What the encoder doesn't write, from the crate's own frame writer (its tests): transients,
# several subframes, every Huffman code book with scale factor adjustments, plain words up to
# 23 bits, joint intensity, sum and difference coding, dynamic range and CRC words, a DSYNC
# word after every subsubframe, the perfect reconstruction filter, both LFE filters, ADPCM
# prediction with and without the frame before's history, and high-frequency vector
# quantization; the ext-* streams with the core's extensions, XBR over X96 among them; the
# xll-ext-* streams, lossless audio of zero residual over cores with XBR, XCH and XXCH, two XXCH
# sets among them; and the xll-x96* streams, lossless audio at 96 kHz over 48 kHz cores. The
# test name matches the four tests that write them.
PIERIA_WRITE_CRAFTED="$PWD" cargo test --quiet -p pieria-dts --lib crafted_files_are_current

# The 5.1 stream in Matroska, MP4 and MPEG-TS.
# shellcheck disable=SC2086
ffmpeg $quiet -i 5.1-768.dts -c copy -bitexact 5.1.mkv
# shellcheck disable=SC2086
ffmpeg $quiet -i 5.1-768.dts -c copy -bitexact 5.1.mp4
# shellcheck disable=SC2086
ffmpeg $quiet -i 5.1-768.dts -c copy -bitexact 5.1.ts

python3 reference.py . > reference.txt

# The core's extensions (XCH, XXCH, X96, XBR), which no free encoder writes: the ext-* streams,
# from the crate's frame writer above, and extensions-reference.txt and xbr-reference.txt,
# ffmpeg's decode of them.
python3 extensions.py > extensions-reference.txt
python3 extensions.py xbr > xbr-reference.txt
python3 extensions.py x96 > x96-reference.txt

# DTS-HD Master Audio's lossless extension, which no free encoder writes: streams written by
# xll.py from PCM made there, two of them over cores from ffmpeg's encoder, and
# xll-reference.txt; xll.py checks that ffmpeg's decoder gives each stream back as written.
python3 xll.py

# ffmpeg's decode of the xll-ext-* streams, its fixed-point decode of the extended cores, as
# each channel's CRC-32.
python3 xll_ext.py > xll-ext-reference.txt
python3 xll_ext.py x96 > xll-x96-reference.txt

# DTS-HD low bit rate coding (LBR, DTS Express), which no free encoder writes: lbr-tonal.dtshd,
# tones only, from the crate's LBR writer (its tests), and lbr-reference.txt, ffmpeg's decode of
# it, sampled.
PIERIA_WRITE_CRAFTED="$PWD" cargo test --quiet -p pieria-dts --lib crafted_lbr_file_is_current
python3 lbr.py > lbr-reference.txt
# lbr-noise.dtshd, grid 1 chunks whose noise ffmpeg adds, from the same writer, and
# lbr-noise-reference.txt, ffmpeg's decode of it, sampled, and lbr-noise-floor.f32, a frame of it
# at level 0.
PIERIA_WRITE_CRAFTED="$PWD" cargo test --quiet -p pieria-dts --lib crafted_lbr_noise_file_is_current
python3 lbr_noise.py > lbr-noise-reference.txt
# lbr-high.dtshd, grid 1 chunks in every frame, whose noise ffmpeg adds in subbands 2 to 31, from
# the same writer, and lbr-high-reference.txt, ffmpeg's decode of it, sampled.
PIERIA_WRITE_CRAFTED="$PWD" cargo test --quiet -p pieria-dts --lib crafted_lbr_high_file_is_current
python3 lbr_high.py > lbr-high-reference.txt
# lbr-cut.dtshd, grid 1 chunks cut short, from the same writer, and lbr-cut-reference.txt,
# ffmpeg's decode of it, sampled.
PIERIA_WRITE_CRAFTED="$PWD" cargo test --quiet -p pieria-dts --lib crafted_lbr_cut_file_is_current
python3 lbr_cut.py > lbr-cut-reference.txt
# lbr-samples.dtshd, first time samples chunks under each quantizer, from the same writer, and
# lbr-samples-reference.txt, ffmpeg's decode of it, sampled.
PIERIA_WRITE_CRAFTED="$PWD" cargo test --quiet -p pieria-dts --lib crafted_lbr_samples_file_is_current
python3 lbr_samples.py > lbr-samples-reference.txt
# lbr-edges.dtshd, first time samples chunks under quantizers that tell subbands apart and cut at
# the edges of what ffmpeg reads, from the same writer, and lbr-edges-reference.txt, ffmpeg's
# decode of its left channel, the same as its right, sampled.
PIERIA_WRITE_CRAFTED="$PWD" cargo test --quiet -p pieria-dts --lib crafted_lbr_edges_file_is_current
python3 lbr_edges.py > lbr-edges-reference.txt
# lbr-lpc.dtshd, subband 2's LPC codes over its samples, from the same writer, and
# lbr-lpc-reference.txt, ffmpeg's decode of both channels, sampled.
PIERIA_WRITE_CRAFTED="$PWD" cargo test --quiet -p pieria-dts --lib crafted_lbr_lpc_file_is_current
python3 lbr_lpc.py > lbr-lpc-reference.txt
# lbr-low.dtshd, subbands 0 and 1 in high resolution grid chunks, from the same writer, and
# lbr-low-reference.txt, ffmpeg's decode of both channels, sampled.
PIERIA_WRITE_CRAFTED="$PWD" cargo test --quiet -p pieria-dts --lib crafted_lbr_low_file_is_current
python3 lbr_low.py > lbr-low-reference.txt
# lbr-drift.dtshd, LPC code sets at and past the drift limit, codes that diverge and their
# aftermath, from the same writer, and lbr-drift-reference.txt, ffmpeg's decode of both channels,
# sampled.
PIERIA_WRITE_CRAFTED="$PWD" cargo test --quiet -p pieria-dts --lib crafted_lbr_drift_file_is_current
python3 lbr_drift.py > lbr-drift-reference.txt
# lbr-carried.dtshd, LPC code sets past the drift limit followed by sets within it that carry
# their error on, from the same writer, and lbr-carried-reference.txt, ffmpeg's decode of both
# channels, sampled.
PIERIA_WRITE_CRAFTED="$PWD" cargo test --quiet -p pieria-dts --lib crafted_lbr_carried_file_is_current
python3 lbr_carried.py > lbr-carried-reference.txt
# lbr-bound.dtshd, LPC code sets at levels that put frames within and past the audibility bound
# of ffmpeg's decoder, from the same writer, and lbr-bound-reference.txt, ffmpeg's decode of both
# channels, sampled. lbr-bound-x86-reference.txt is another build's decode, of ffmpeg n9.1 built
# by GCC for x86-64 without fused multiply-adds, which this script can't make on other
# hardware: there, `ffmpeg -f dts -i lbr-bound.dtshd -f f32le x86.f32`, then
# `python3 lbr_bound.py x86.f32 > lbr-bound-x86-reference.txt`.
PIERIA_WRITE_CRAFTED="$PWD" cargo test --quiet -p pieria-dts --lib crafted_lbr_bound_file_is_current
python3 lbr_bound.py > lbr-bound-reference.txt
# lbr-second.dtshd, lbr-second-24.dtshd and lbr-second-32.dtshd, second time samples chunks at
# three bit rates, from the same writer, and their references, ffmpeg's decode of both channels,
# sampled.
PIERIA_WRITE_CRAFTED="$PWD" cargo test --quiet -p pieria-dts --lib crafted_lbr_second_files_are_current
for name in lbr-second lbr-second-24 lbr-second-32; do
    python3 lbr_second.py "$name.dtshd" > "$name-reference.txt"
done
# lbr-stereo.dtshd, grid 1 stereo parts, from the same writer, and lbr-stereo-reference.txt,
# ffmpeg's decode of both channels, sampled.
PIERIA_WRITE_CRAFTED="$PWD" cargo test --quiet -p pieria-dts --lib crafted_lbr_stereo_file_is_current
python3 lbr_stereo.py > lbr-stereo-reference.txt
