#!/bin/sh
# Makes the AAC files the tests decode: synthetic tones, noise, chirps and clicks from ffmpeg, a
# third of a second each, nothing from a real library, encoded as ADTS by two independent
# encoders: ffmpeg's own (`aac`) and Apple's AudioToolbox through ffmpeg (`aac_at`). Clicks make
# the encoders switch to short windows. ffmpeg's encoder is told not to use noise bands except in
# one file, as noise can't be compared sample by sample. Run it from this folder; the files are
# committed, so this is only needed to change them.
set -eu

quiet='-hide_banner -loglevel error -y'

# A signal of kind $1 at $2 Hz in ffmpeg's channel layout $3, each channel a little different.
signal() {
  case $1 in
    sine) e='0.3*sin((440+110*CH)*2*PI*t)' ;;
    noise) e='0.2*(random(CH)*2-1)' ;;
    chirp) e='0.3*sin(2*PI*(100+3000*t+200*CH)*t)' ;;
    clicks) e='0.05*sin((330+55*CH)*2*PI*t)+0.7*lt(mod(t+0.01*CH\,0.1)\,0.002)*sin(7000*2*PI*t)' ;;
  esac
  n=$(ffprobe -v error -f lavfi -i "anullsrc=cl=$3" -show_entries stream=channels -of csv=p=0)
  exprs=''
  c=0
  while [ "$c" -lt "$n" ]; do
    exprs="$exprs${exprs:+|}$(echo "$e" | sed "s/CH/$c/g")"
    c=$((c + 1))
  done
  printf 'aevalsrc=exprs=%s:c=%s:s=%s:d=0.33' "$exprs" "$3" "$2"
}

# $1 name, $2 encoder, $3 bit rate, then signal's arguments, then options for the encoder.
encode() {
  name=$1 encoder=$2 rate=$3
  shift 3
  src=$(signal "$1" "$2" "$3")
  shift 3
  # shellcheck disable=SC2086
  ffmpeg $quiet -f lavfi -i "$src" -c:a "$encoder" -b:a "$rate" "$@" "$name.aac"
}

encode ff-mono-8k-sine aac 24k sine 8000 mono -aac_pns 0
encode ff-mono-7k-chirp aac 16k chirp 7350 mono -aac_pns 0
encode ff-mono-16k-clicks aac 32k clicks 16000 mono -aac_pns 0
encode ff-stereo-44k-clicks aac 128k clicks 44100 stereo -aac_pns 0
encode ff-stereo-96k-noise aac 160k noise 96000 stereo -aac_pns 0
encode ff-quad-32k-chirp aac 96k chirp 32000 4.0 -aac_pns 0
encode ff-5.1-48k-chirp aac 192k chirp 48000 5.1 -aac_pns 0
encode ff-stereo-22k-noise-bands aac 40k clicks 22050 stereo
encode at-stereo-48k-clicks aac_at 96k clicks 48000 stereo
encode at-mono-12k-chirp aac_at 24k chirp 12000 mono
encode at-stereo-24k-sine aac_at 48k sine 24000 stereo
encode at-3.0-32k-sine aac_at 96k sine 32000 3.0
encode at-5.0-44k-noise aac_at 192k noise 44100 5.0
encode at-7.1-48k-clicks aac_at 256k clicks 48000 '7.1(wide)'

# Program configurations from ffmpeg's encoder, which writes one into the first ADTS frame for
# layouts without a channel configuration, and ffmpeg's decode of each, every fourth sample of
# each channel, the channels one after the other in the order the program lists them.
encode ff-hexagonal-32k-chirp aac 128k chirp 32000 hexagonal -aac_pns 0
encode ff-7.1wide-16k-sine aac 96k sine 16000 '7.1(wide)' -aac_pns 0
for name in ff-hexagonal-32k-chirp ff-7.1wide-16k-sine; do
  ffmpeg $quiet -channel_order coded -i "$name.aac" -f f32le "$name.f32"
  python3 - "$name" <<'PY'
import array, subprocess, sys
name = sys.argv[1]
n = int(subprocess.run(["ffprobe", "-v", "error", "-show_entries", "stream=channels", "-of",
                        "csv=p=0", name + ".aac"], capture_output=True, text=True).stdout)
a = array.array("f")
a.frombytes(open(name + ".f32", "rb").read())
open(name + "-ffmpeg.f32", "wb").write(array.array("f", [v for c in range(n) for v in a[c::n][::4]]).tobytes())
PY
  rm "$name.f32"
done

# program-{order,change,reset}.aac and their -ffmpeg.f32: crafted streams with program
# configurations in their frames, written by the script that observes them.
(cd ../../src/tables && python3 program_measure.py)

# cce-{dependent,independent,changes}.aac and their -ffmpeg.f32: crafted streams with coupling channel
# elements, written by the script that observes them.
(cd ../../src/tables && python3 cce_measure.py)

# sbr-qmf-core.aac and sbr-qmf-ffmpeg.f32: crafted frames and ffmpeg's SBR output for them,
# written by the script that measures SBR's filter banks.
(cd ../../src/tables && python3 sbr_qmf_measure.py)

# sbr-adjust-ffmpeg.f32: ffmpeg's SBR output for crafted frames with two envelopes a frame, written
# by the script that measures SBR's gains.
(cd ../../src/tables && python3 sbr_adjust_measure.py)

# sbr-noise-ffmpeg.f32: ffmpeg's SBR output for crafted frames with noise, written by the
# script that measures SBR's noise.
(cd ../../src/tables && python3 sbr_floor_measure.py)

# sbr-sine-ffmpeg.f32: ffmpeg's SBR output for crafted frames with sinusoids, written by the
# script that measures SBR's sinusoids.
(cd ../../src/tables && python3 sbr_sine_measure.py)

# sbr-decode-{mono,pair,coupled}.aac and their -ffmpeg.f32: crafted HE-AAC streams covering SBR's
# decoder and ffmpeg's output for them, written by the script that checks what ffmpeg refuses.
(cd ../../src/tables && python3 sbr_decode_measure.py)

# sbr-decode-invf{,-changes,-pair,-short,-short-pair,-onset,-quiet}.aac and their -ffmpeg.f32:
# crafted HE-AAC streams covering SBR's inverse filtering and ffmpeg's output for them, written
# by the script that measures it.
(cd ../../src/tables && python3 sbr_invf_measure.py)

# ps-hybrid-{mono,10,20,34}.aac, ps-hybrid-{10,20,34}-ffmpeg.f32 and ps-hybrid-gains.txt: crafted
# HE-AACv2 streams of IID alone, the same frames without parametric stereo, ffmpeg's output and the
# gains it gives, written by the script that measures parametric stereo's hybrid bands.
(cd ../../src/tables && python3 ps_hybrid_measure.py)

# ps-decode-{a,b,c,late,r0}.aac and their -ffmpeg.f32 (every 16th sample): crafted HE-AACv2
# streams covering what ffmpeg carries between frames with and without parametric stereo data,
# written by the script that makes the decoder's tests.
(cd ../../src/tables && python3 ps_decode_measure.py)

# HE-AAC (SBR, profile 4) from AudioToolbox, whose SBR data the SBR reader's tests read: the
# output rate is twice the core's.
encode at-he-mono-44k-chirp aac_at 32k chirp 44100 mono -profile:a 4
encode at-he-stereo-48k-clicks aac_at 48k clicks 48000 stereo -profile:a 4
encode at-he-stereo-32k-noise aac_at 32k noise 32000 stereo -profile:a 4
encode at-he-stereo-24k-sine aac_at 24k sine 24000 stereo -profile:a 4

# HE-AACv2 (SBR and parametric stereo, profile 29) from AudioToolbox: a mono core whose SBR data
# carries parametric stereo.
encode at-hev2-stereo-44k-sine aac_at 24k sine 44100 stereo -profile:a 28

# ffmpeg's decode of each HE-AAC file above: interleaved 32-bit floats in the order the frames
# code the channels, two the same for a mono core, which the end-to-end tests compare with
# Pieria's decode sample by sample.
for name in at-he-mono-44k-chirp at-he-stereo-48k-clicks at-he-stereo-32k-noise \
  at-he-stereo-24k-sine at-hev2-stereo-44k-sine; do
  ffmpeg $quiet -channel_order coded -i "$name.aac" -f f32le "$name-ffmpeg.f32"
done

# The mono and a stereo HE-AAC file in MP4 and Matroska, their frames copied as they are: ffmpeg
# writes an AudioSpecificConfig of the core alone (implicit signalling), so the first frame's SBR
# data says the stream is HE-AAC.
for name in at-he-mono-44k-chirp at-he-stereo-48k-clicks; do
  ffmpeg $quiet -i "$name.aac" -c copy -bitexact "$name.m4a"
  ffmpeg $quiet -i "$name.aac" -c copy -bitexact "$name.mka"
done

# ffmpeg's decode of the HE-AACv2 file behind a config whose parametric stereo flag is clear
# (the sync extensions: SBR to 44100 Hz, then 0x548 with its flag 0), one channel, every fourth
# sample: its frames copied into MP4 and the config there replaced.
ffmpeg $quiet -i at-hev2-stereo-44k-sine.aac -c copy -bitexact ps0.m4a
python3 - ps0.m4a <<'PY'
import struct, sys
CONTAINERS = {b"moov", b"trak", b"mdia", b"minf", b"stbl"}
def boxes(d):
    i = 0
    while i < len(d):
        n, kind = struct.unpack(">I4s", d[i:i + 8])
        yield kind, d[i + 8:i + n]
        i += n
def box(kind, body):
    return struct.pack(">I4s", len(body) + 8, kind) + body
def size(n):
    return bytes([0x80 | n >> 21 & 0x7F, 0x80 | n >> 14 & 0x7F, 0x80 | n >> 7 & 0x7F, n & 0x7F])
def descriptor(tag, body):
    return bytes([tag]) + size(len(body)) + body
def read_descriptor(b, i):
    tag, n = b[i], 0
    i += 1
    while True:
        n = n << 7 | b[i] & 0x7F
        i += 1
        if not b[i - 1] & 0x80:
            return tag, b[i:i + n], i + n
bits = "00010" + "0111" + "0001" + "000" + format(0x2B7, "011b") + "00101" + "1" + "0100"
bits += format(0x548, "011b") + "0"
bits += "0" * (-len(bits) % 8)
asc = int(bits, 2).to_bytes(len(bits) // 8, "big")
def esds(body):
    _, es, _ = read_descriptor(body, 4)
    _, dc, j = read_descriptor(es, 3)
    _, _, k = read_descriptor(dc, 13)
    dc = dc[:13] + descriptor(5, asc) + dc[k:]
    return body[:4] + descriptor(3, es[:3] + descriptor(4, dc) + es[j:])
def rewrite(kind, body):
    if kind in CONTAINERS:
        return box(kind, b"".join(rewrite(k, b) for k, b in boxes(body)))
    if kind == b"stsd":
        return box(kind, body[:8] + b"".join(rewrite(k, b) for k, b in boxes(body[8:])))
    if kind == b"mp4a":
        return box(kind, body[:28] + b"".join(
            box(k, esds(b)) if k == b"esds" else box(k, b) for k, b in boxes(body[28:])))
    return box(kind, body)
data = open(sys.argv[1], "rb").read()
open(sys.argv[1], "wb").write(b"".join(rewrite(k, b) for k, b in boxes(data)))
PY
ffmpeg -hide_banner -loglevel fatal -y -i ps0.m4a -f f32le ps0.f32
python3 - <<'PY'
import array
a = array.array("f")
a.frombytes(open("ps0.f32", "rb").read())
open("at-hev2-stereo-44k-sine-ps0-ffmpeg.f32", "wb").write(a[::4].tobytes())
PY
rm ps0.m4a ps0.f32
