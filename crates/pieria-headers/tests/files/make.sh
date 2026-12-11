#!/bin/sh
# Makes the raw H.264 and HEVC streams in this folder, one generated frame each, with ffmpeg
# run as a black box: nothing from a real library. Their parameter sets are what the tests
# read. Run it from this folder; the files are committed, so this is only needed to change them.
set -eu

quiet='-hide_banner -loglevel error -y -bitexact'
frame() { printf 'testsrc2=size=%s:rate=24:duration=0.042' "$1"; }

# 1080p High, coded as 1088 lines and cropped.
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$(frame 1920x1080)" -frames:v 1 \
  -c:v libx264 -preset ultrafast -crf 51 -profile:v high h264-1080p.h264

# 10-bit HDR10: BT.2020 primaries and matrix, PQ transfer, limited range.
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$(frame 64x48)" -frames:v 1 \
  -vf setparams=color_primaries=bt2020:color_trc=smpte2084:colorspace=bt2020nc:range=tv \
  -c:v libx264 -preset ultrafast -crf 51 -pix_fmt yuv420p10le h264-hdr10.h264

# 4:2:2, full range.
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$(frame 64x48)" -frames:v 1 \
  -vf setparams=range=pc -c:v libx264 -preset ultrafast -crf 51 -pix_fmt yuv422p h264-422.h264

# Interlaced 720x480 with a 40:33 sample aspect ratio and 30000/1001 timing.
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "testsrc2=size=720x480:rate=30000/1001:duration=0.034" -frames:v 1 \
  -vf setsar=40/33 -flags +ildct+ilme -c:v libx264 -preset ultrafast -crf 51 \
  -x264-params tff=1 h264-interlaced.h264

# HEVC 1080p Main, cropped by its conformance window.
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$(frame 1920x1080)" -frames:v 1 \
  -c:v libx265 -preset ultrafast -crf 51 -x265-params log-level=error:info=0 hevc-1080p.h265

# HEVC Main 10 marked as HDR10.
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$(frame 64x48)" -frames:v 1 \
  -vf setparams=color_primaries=bt2020:color_trc=smpte2084:colorspace=bt2020nc:range=tv \
  -c:v libx265 -preset ultrafast -crf 51 -pix_fmt yuv420p10le -x265-params log-level=error:info=0 \
  hevc-hdr10.h265

# HEVC 4:2:2 at 10 bits, a range extensions profile, with a 4:3 sample aspect ratio.
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$(frame 64x48)" -frames:v 1 -vf setsar=4/3 \
  -c:v libx265 -preset ultrafast -crf 51 -pix_fmt yuv422p10le -x265-params log-level=error:info=0 \
  hevc-422.h265

# HEVC with three temporal sub-layers.
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$(frame 64x48)" -frames:v 1 \
  -c:v libx265 -preset medium -crf 51 -x265-params log-level=error:temporal-layers=3:info=0 \
  hevc-sublayers.h265

# Configuration records, as ffmpeg's MP4 and Matroska muxers and Apple's write them. The tests
# read them out with Pieria's own container readers.
short='testsrc2=size=128x96:rate=24:duration=0.25'
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$short" -c:v libx264 -preset ultrafast -crf 40 -profile:v baseline avc-baseline.mp4
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$short" -c:v libx264 -preset medium -crf 40 -pix_fmt yuv420p10le avc-high10.mp4
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$short" -c:v libx264 -preset medium -crf 40 -pix_fmt yuv422p avc-high422.mkv
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$short" -c:v libx265 -preset medium -crf 40 -tag:v hvc1 \
  -x265-params log-level=error:temporal-layers=3:info=0 hevc-sublayers.mp4
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$short" -c:v libx265 -preset medium -crf 40 -pix_fmt yuv444p \
  -x265-params log-level=error:info=0 hevc-444.mkv
# HEVC records for parameter sets x265 doesn't write: a frame from x265 with wavefronts on or
# off, its sequence parameter set given a VUI bitstream restriction with a minimum spatial
# segmentation of 37, and its picture parameter set given two tile columns or not
# (segmentation.py), copied by ffmpeg into MP4 with an hvc1 sample entry, as Melete copies HEVC.
work="$(mktemp -d)"
for wpp in 1 0; do
  # shellcheck disable=SC2086
  ffmpeg $quiet -f lavfi -i "$(frame 64x48)" -frames:v 1 -c:v libx265 -preset ultrafast \
    -crf 51 -x265-params log-level=error:info=0:ctu=16:wpp=$wpp -f hevc "$work/wpp$wpp.hevc"
done
python3 segmentation.py "$work/wpp1.hevc" "$work/wavefronts.hevc" 37
python3 segmentation.py "$work/wpp0.hevc" "$work/slices.hevc" 37
python3 segmentation.py "$work/wpp0.hevc" "$work/tiles.hevc" 37 2 1
python3 segmentation.py "$work/wpp1.hevc" "$work/tiles-wavefronts.hevc" 37 2 1
for kind in wavefronts slices tiles tiles-wavefronts; do
  # shellcheck disable=SC2086
  ffmpeg $quiet -i "$work/$kind.hevc" -c copy -tag:v hvc1 "hevc-segmentation-$kind.mp4"
done
rm -r "$work"
# Apple's encoders and muxer, through avconvert, where it's installed.
if command -v avconvert > /dev/null; then
  source="$(mktemp -d)/source.mov"
  # shellcheck disable=SC2086
  ffmpeg $quiet -f lavfi -i "$short" -c:v prores_ks "$source"
  avconvert -s "$source" -p PresetHighestQuality -o avc-apple.mov --replace > /dev/null 2>&1
  avconvert -s "$source" -p PresetHEVCHighestQuality -o hevc-apple.mov --replace > /dev/null 2>&1
  rm -r "$(dirname "$source")"
fi

# AV1 from SVT-AV1: a raw OBU stream, and configuration records in MP4 and Matroska.
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$(frame 1920x1080)" -frames:v 1 \
  -c:v libsvtav1 -preset 12 -crf 63 -svtav1-params enable-tf=0 -f obu av1-1080p.obu
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$short" \
  -vf setparams=color_primaries=bt2020:color_trc=smpte2084:colorspace=bt2020nc:range=tv \
  -c:v libsvtav1 -preset 12 -crf 60 -pix_fmt yuv420p10le av1-hdr10.mp4
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$short" \
  -vf setparams=color_primaries=bt709:color_trc=bt709:colorspace=bt709:range=pc \
  -c:v libsvtav1 -preset 12 -crf 60 av1-full-range.mkv

# Dolby Vision 8.4 from Apple's encoder and muxer, given an HLG source; then ffmpeg's Matroska
# muxer, and ffmpeg with SVT-AV1 for profile 10. Needs avconvert, and Swift with AVFoundation.
if command -v avconvert > /dev/null && command -v swiftc > /dev/null; then
  work="$(mktemp -d)"
  # shellcheck disable=SC2086
  ffmpeg $quiet -f lavfi -i "$short" \
    -vf setparams=color_primaries=bt2020:color_trc=arib-std-b67:colorspace=bt2020nc:range=tv,format=yuv422p10le \
    -c:v prores_ks -color_primaries bt2020 -color_trc arib-std-b67 -colorspace bt2020nc "$work/hlg.mov"
  swiftc -O -o "$work/dolby-vision" dolby-vision.swift
  "$work/dolby-vision" "$work/hlg.mov" dv-apple.mov
  # shellcheck disable=SC2086
  ffmpeg $quiet -i dv-apple.mov -c copy dv-hevc.mkv
  # shellcheck disable=SC2086
  ffmpeg $quiet -i dv-apple.mov -c:v libsvtav1 -preset 12 -crf 60 -dolbyvision 1 \
    -strict unofficial dv-av1.mp4
  rm -r "$work"
fi

# AC-3 and E-AC-3 from ffmpeg's encoders: raw streams, and dac3 and dec3 boxes in MP4. A tenth
# of a second each, a few frames.
six='aevalsrc=exprs=sin(440*2*PI*t)|sin(550*2*PI*t)|sin(660*2*PI*t)|sin(110*2*PI*t)|sin(770*2*PI*t)|sin(880*2*PI*t):c=5.1:s=48000:d=0.1'
two='aevalsrc=exprs=sin(440*2*PI*t)|sin(550*2*PI*t):c=stereo:s=44100:d=0.1'
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$six" -c:a ac3 -b:a 384k ac3-5.1.ac3
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$two" -c:a ac3 -b:a 192k ac3-stereo.mp4
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$six" -c:a eac3 -b:a 384k eac3-5.1.mp4
# With mixing and informational metadata in every frame's header.
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$six" -c:a eac3 -b:a 384k -dmix_mode ltrt -ltrt_cmixlev 0.5 \
  -loro_surmixlev 0.5 -room_type large -mixing_level 100 -ad_conv_type standard \
  eac3-metadata.eac3

# DTS core from ffmpeg's encoder: a raw 5.1 stream and stereo in MP4. ffmpeg encodes neither
# DTS-HD nor the ddts box.
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$six" -c:a dca -strict -2 -b:a 768k dts-5.1.dts
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$two" -c:a dca -strict -2 -b:a 384k dts-stereo.mp4

# Opus and FLAC: ffmpeg's encoders into MP4 (dOps, dfLa), Matroska (the codec private data) and
# a raw FLAC file; and, where avconvert is installed, Apple's encoders and MP4 muxer.
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$six" -c:a libopus -b:a 192k opus-5.1.mkv
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$two" -c:a libopus -b:a 96k opus-stereo.mp4
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$six" -c:a flac flac-5.1.mp4
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$two" -c:a flac -sample_fmt s32 -bits_per_raw_sample 24 flac-24.mkv
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$two" -c:a flac -sample_fmt s16 flac-stereo.flac
if command -v afconvert > /dev/null; then
  work="$(mktemp -d)"
  # A quarter of a second: Apple's FLAC encoder writes no audio for less than one 4608-sample
  # block.
  # shellcheck disable=SC2086
  ffmpeg $quiet -f lavfi -i "$(echo "$two" | sed 's/d=0.1/d=0.25/')" -c:a pcm_s16le "$work/two.wav"
  afconvert -f mp4f -d opus "$work/two.wav" opus-apple.mp4
  afconvert -f mp4f -d flac "$work/two.wav" flac-apple.mp4
  rm -r "$work"
fi

# AAC: ffmpeg's LC encoder into MP4, ADTS and Matroska with the same settings, so the three can
# be compared; 7.1 (channel configuration 12) and 2.1 (a program configuration). Then, where
# avconvert is installed, Apple's HE-AAC, HE-AACv2 and ELD encoders and MP4 muxer, and HE-AAC
# as ADTS.
for container in mp4 aac mkv; do
  case $container in
    aac) format=adts ;;
    mkv) format=matroska ;;
    *) format=$container ;;
  esac
  # shellcheck disable=SC2086
  ffmpeg $quiet -f lavfi -i "$two" -c:a aac -f $format aac-stereo.$container
done
eight='aevalsrc=exprs=sin(440*2*PI*t)|sin(550*2*PI*t)|sin(660*2*PI*t)|sin(110*2*PI*t)|sin(770*2*PI*t)|sin(880*2*PI*t)|sin(990*2*PI*t)|sin(330*2*PI*t):c=7.1:s=48000:d=0.1'
three='aevalsrc=exprs=sin(440*2*PI*t)|sin(550*2*PI*t)|sin(110*2*PI*t):c=2.1:s=48000:d=0.1'
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$eight" -c:a aac aac-7.1.mp4
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$three" -c:a aac aac-2.1.mp4
if command -v afconvert > /dev/null; then
  work="$(mktemp -d)"
  # shellcheck disable=SC2086
  ffmpeg $quiet -f lavfi -i 'aevalsrc=exprs=sin(440*2*PI*t)|sin(550*2*PI*t):c=stereo:s=48000:d=0.25' \
    -c:a pcm_s16le "$work/two.wav"
  afconvert -f mp4f -d aach "$work/two.wav" aac-he-apple.mp4
  afconvert -f mp4f -d aacp "$work/two.wav" aac-hev2-apple.mp4
  afconvert -f mp4f -d aace "$work/two.wav" aac-eld-apple.mp4
  afconvert -f adts -d aach "$work/two.wav" aac-he-apple.aac
  rm -r "$work"
fi

# TrueHD from ffmpeg's encoder, in Matroska: a stream without Atmos.
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$six" -c:a truehd -strict -2 truehd-5.1.mkv
