#!/bin/sh
# Makes the AC-3 files the tests decode, with ffmpeg's AC-3 encoders run as a black box on
# tones with a little noise, a sixth of a second or less, nothing from a real library; then
# reference.txt, ffmpeg's decode of each file, which the tests compare with theirs. Run it
# from this folder; the files are committed, so this is only needed to change them.
#
# ffmpeg's encoder sets every dither flag, never switches to short blocks and sends no dynamic
# range words, so a few files are edited by the crate's `craft` example to have them; and since
# dither is noise that no two decoders draw alike, the references are ffmpeg's decode of copies
# with dither cleared, against which the tests decode with dither off.
set -eu

quiet='-hide_banner -loglevel error -y'
craft="cargo run --quiet --release -p pieria-ac3 --example craft --"

# A signal of $1 channels in ffmpeg's layout $2, at $3 Hz for $4 seconds: a different pair of
# tones on each channel, and quiet noise, so that every quantizer is used.
signal() {
  exprs=''
  c=0
  while [ "$c" -lt "$1" ]; do
    exprs="$exprs${exprs:+|}0.2*sin($((440 + 110 * c))*2*PI*t)+0.05*sin($((3001 + 1700 * c))*2*PI*t)+0.01*(random($c)*2-1)"
    c=$((c + 1))
  done
  printf 'aevalsrc=exprs=%s:c=%s:s=%s:d=%s' "$exprs" "$2" "$3" "$4"
}

# $1 file, $2 channels, $3 layout, $4 rate, then encoder options.
encode() {
  out=$1 n=$2 layout=$3 rate=$4
  shift 4
  # shellcheck disable=SC2086
  ffmpeg $quiet -f lavfi -i "$(signal "$n" "$layout" "$rate" 0.15)" -bitexact "$@" "$out"
}

# Every audio coding mode, with and without LFE.
encode mono.ac3 1 mono 48000 -c:a ac3 -b:a 96k -dialnorm -27
encode mono-lfe.ac3 2 FC+LFE 48000 -c:a ac3 -b:a 128k
encode stereo.ac3 2 stereo 44100 -c:a ac3 -b:a 192k
encode stereo-lfe.ac3 3 2.1 48000 -c:a ac3 -b:a 224k
encode 3-0.ac3 3 3.0 48000 -c:a ac3 -b:a 256k
encode 2-1.ac3 3 '3.0(back)' 48000 -c:a ac3 -b:a 256k
encode 3-1.ac3 4 4.0 48000 -c:a ac3 -b:a 320k
encode 2-2.ac3 4 'quad(side)' 48000 -c:a ac3 -b:a 320k
encode 3-2.ac3 5 '5.0(side)' 48000 -c:a ac3 -b:a 384k
encode 5.1.ac3 6 '5.1(side)' 48000 -c:a ac3 -b:a 448k
# Sample rates and bit rates: the lowest and highest each allows, with coupling where the
# encoder chooses it.
encode stereo-32k.ac3 2 stereo 32000 -c:a ac3 -b:a 64k
encode 5.1-32k-640.ac3 6 '5.1(side)' 32000 -c:a ac3 -b:a 640k
encode 5.1-44k-192.ac3 6 '5.1(side)' 44100 -c:a ac3 -b:a 192k
encode mono-32.ac3 1 mono 48000 -c:a ac3 -b:a 32k
# Coupling forced on from each start band that changes the rematrixing bands, and off.
encode coupling-0.ac3 2 stereo 48000 -c:a ac3 -b:a 128k -channel_coupling 1 -cpl_start_band 0
encode coupling-1.ac3 2 stereo 48000 -c:a ac3 -b:a 128k -channel_coupling 1 -cpl_start_band 1
encode coupling-5.ac3 6 '5.1(side)' 48000 -c:a ac3 -b:a 384k -channel_coupling 1 -cpl_start_band 5
encode no-coupling.ac3 2 stereo 48000 -c:a ac3 -b:a 96k -channel_coupling 0
# ffmpeg's fixed-point encoder, which makes different choices.
encode fixed-stereo.ac3 2 stereo 48000 -c:a ac3_fixed -b:a 192k
encode fixed-5.1.ac3 6 '5.1(side)' 48000 -c:a ac3_fixed -b:a 448k
# Annex D's syntax (bsid 6), which the downmix options make the encoder write.
encode annex-d.ac3 6 '5.1(side)' 48000 -c:a ac3 -b:a 448k -dmix_mode ltrt -ad_conv_type standard
# Clicks, for transients.
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "aevalsrc=exprs=0.3*sin(440*2*PI*t)+if(lt(mod(t\,0.05)\,0.001)\,0.7\,0):s=48000:d=0.15" \
  -bitexact -ac 2 -c:a ac3 -b:a 192k clicks.ac3

# Edited: short blocks in a stereo and a 5.1 file; dynamic range words in each frame (from
# +24 dB to −24 dB) and heavy compression, in the annex D file whose extra fields make room.
$craft stereo.ac3 short-stereo.ac3 short=011010
$craft 5.1.ac3 short-5.1.ac3 short=100111
$craft annex-d.ac3 dynrng.ac3 dynrng=7f,10,e0,80,c5
$craft annex-d.ac3 compr.ac3 dynrng=e0 compr=c0

# AC-3 in Matroska and MP4, and a short E-AC-3 stream.
# shellcheck disable=SC2086
ffmpeg $quiet -i stereo.ac3 -c copy -bitexact stereo.mkv
# shellcheck disable=SC2086
ffmpeg $quiet -i 5.1.ac3 -c copy -bitexact 5.1.mp4
encode eac3.eac3 2 stereo 48000 -c:a eac3 -b:a 96k

# E-AC-3 from ffmpeg's encoder, which writes six-block frames with one exponent strategy for the
# frame, dither everywhere and none of annex E's tools: modes with and without LFE, the three
# sample rates, from 24 to 1024 kbit/s, and coupling forced on and off.
encode mono.eac3 1 mono 48000 -c:a eac3 -b:a 32k
encode mono-lfe.eac3 2 FC+LFE 48000 -c:a eac3 -b:a 96k
encode stereo.eac3 2 stereo 44100 -c:a eac3 -b:a 192k
encode stereo-32k.eac3 2 stereo 32000 -c:a eac3 -b:a 24k
encode 2.1.eac3 3 2.1 48000 -c:a eac3 -b:a 192k
encode 2-1.eac3 3 '3.0(back)' 48000 -c:a eac3 -b:a 192k
encode 3-1.eac3 4 4.0 48000 -c:a eac3 -b:a 256k
encode 2-2.eac3 4 'quad(side)' 48000 -c:a eac3 -b:a 256k
encode 5.1.eac3 6 '5.1(side)' 48000 -c:a eac3 -b:a 640k
encode 5.1-1024.eac3 6 '5.1(side)' 48000 -c:a eac3 -b:a 1024k
encode 5.1-44k.eac3 6 '5.1(side)' 44100 -c:a eac3 -b:a 192k
encode coupling-1.eac3 2 stereo 48000 -c:a eac3 -b:a 128k -channel_coupling 1 -cpl_start_band 1
encode coupling-5.eac3 6 '5.1(side)' 48000 -c:a eac3 -b:a 384k -channel_coupling 1 -cpl_start_band 5
encode no-coupling.eac3 2 stereo 48000 -c:a eac3 -b:a 96k -channel_coupling 0
# What ffmpeg's encoder doesn't write, from the crate's own frame writer (its tests): frames of
# one, two and three blocks with every kind of metadata, block switching and per-block exponent
# strategies; 7.1 as a 5.1 substream and a dependent substream for the back channels; the same
# with dynamic range words that differ between the two; the adaptive hybrid transform, in
# stereo and in 5.1 with coupling and LFE; spectral extension, in stereo and in 5.1 with
# coupling and attenuation; and enhanced coupling with spectral extension, which ffmpeg doesn't
# decode, so it has no reference.
PIERIA_WRITE_CRAFTED="$PWD" cargo test --quiet -p pieria-ac3 --lib crafted_files_are_current
# E-AC-3 in Matroska and MP4.
# shellcheck disable=SC2086
ffmpeg $quiet -i 5.1.eac3 -c copy -bitexact 5.1-eac3.mp4
# shellcheck disable=SC2086
ffmpeg $quiet -f eac3 -i crafted-7.1.eac3 -c copy -bitexact 7.1.mkv

# The references, from copies with dither cleared. The writer's frames have none; it writes its
# streams again for ffmpeg, whose decoder takes each hebap 4 vector from the row after the one
# the specification's index names.
work="$(mktemp -d)"
for f in *.ac3 [!c]*.eac3 coupling-*.eac3; do
  $craft "$f" "$work/$f" nodither
done
PIERIA_WRITE_FOR_FFMPEG="$work" cargo test --quiet -p pieria-ac3 --lib crafted_files_are_current
python3 reference.py "$work" > reference.txt
python3 reference.py "$work" eac3 > reference-eac3.txt
rm -r "$work"
