#!/bin/sh
# Makes the files the audio tests decode, one for each container and codec pieria-audio reads,
# from ffmpeg's tone source run as a black box, nothing from a real library; then
# reference.txt, what ffmpeg made of each. Run it from this folder; the files are committed, so
# this is only needed to change them.
set -eu

quiet='-hide_banner -loglevel error -y'

# A tone at $1 Hz and $2 of full scale, swelling with a period of 0.7 s, faded in over 50 ms
# (the comma escaped for the filter graph).
tone() {
  printf 'min(1\\,t*20)*%s*sin(%s*2*PI*t)*(0.7+0.3*sin(2*PI*t/0.7))' "$2" "$1"
}
stereo="$(tone 440 0.5)|$(tone 660 0.4)"
surround="$(tone 300 0.4)|$(tone 500 0.3)|$(tone 700 0.5)|$(tone 60 0.6)|$(tone 900 0.3)|$(tone 1100 0.2)"
four="$(tone 300 0.4)|$(tone 500 0.3)|$(tone 700 0.5)|$(tone 900 0.3)"

# $1: output, $2: seconds, $3: rate, $4: layout, $5: channel expressions, then the encoder's
# options. Half a second is more than the 400 ms a loudness measurement needs.
make() {
  out=$1 seconds=$2 rate=$3 layout=$4 exprs=$5
  shift 5
  ffmpeg $quiet -f lavfi -i "aevalsrc=exprs=$exprs:s=$rate:d=$seconds:c=$layout" "$@" "$out"
}

make flac.flac 0.5 8000 stereo "$stereo" -c:a flac -sample_fmt s16
make flac.mka 0.5 8000 stereo "$stereo" -c:a flac -sample_fmt s16
make flac.mp4 0.5 8000 stereo "$stereo" -c:a flac -sample_fmt s16
make pcm.wav 0.5 8000 5.1 "$surround" -c:a pcm_s16le
make pcm-rf64.wav 0.5 8000 stereo "$stereo" -c:a pcm_s24le -rf64 always
make pcm.aiff 0.5 8000 stereo "$stereo" -c:a pcm_s16be
make pcm-float.aifc 0.5 8000 stereo "$stereo" -c:a pcm_f32be
make pcm.mka 0.5 8000 stereo "$stereo" -c:a pcm_s24le
make pcm-four.mka 0.5 8000 4.0 "$four" -c:a pcm_s16le
make pcm.mov 0.5 8000 stereo "$stereo" -c:a pcm_s16le
make pcm-in24.mov 0.5 8000 stereo "$stereo" -c:a pcm_s24be
make pcm.m2ts 0.42 48000 stereo "$stereo" -c:a pcm_bluray -sample_fmt s16
# 7.1 with a level of its own on each channel, 1/16 to 8/16 of full scale in ffmpeg's order
# (FL FR FC LFE BL BR SL SR), so each stored channel shows which it is. 16 bits, as ffmpeg's
# encoder writes 24-bit 7.1 as silence.
make pcm-7.1.m2ts 0.02 48000 7.1 "0.0625|0.125|0.1875|0.25|0.3125|0.375|0.4375|0.5" \
  -c:a pcm_bluray -sample_fmt s16
# Its 24-bit twin: ffmpeg's encoder writes it as silence, so each stored channel's samples are
# rewritten to a level of its own, 1/16 for the first to 8/16 for the last.
make pcm-7.1-silent.m2ts 0.02 48000 7.1 "0|0|0|0|0|0|0|0" -c:a pcm_bluray -sample_fmt s32
python3 lpcm_levels.py pcm-7.1-silent.m2ts pcm-7.1-24.m2ts 3 8
rm pcm-7.1-silent.m2ts
make ac3.ac3 0.5 32000 5.1 "$surround" -c:a ac3 -b:a 192k
make ac3.mka 0.5 32000 stereo "$stereo" -c:a ac3 -b:a 64k
make ac3.mp4 0.5 32000 stereo "$stereo" -c:a ac3 -b:a 64k
make ac3.ts 0.5 32000 stereo "$stereo" -c:a ac3 -b:a 64k
make eac3.eac3 0.5 32000 5.1 "$surround" -c:a eac3 -b:a 192k
make eac3.mka 0.5 32000 stereo "$stereo" -c:a eac3 -b:a 64k
make eac3.mp4 0.5 32000 stereo "$stereo" -c:a eac3 -b:a 64k
make eac3.ts 0.5 32000 stereo "$stereo" -c:a eac3 -b:a 64k
make dts.dts 2 8000 5.1 "$surround" -c:a dca -strict -2 -b:a 128k
make dts.mka 0.5 8000 stereo "$stereo" -c:a dca -strict -2 -b:a 48k
make dts.mp4 0.5 8000 stereo "$stereo" -c:a dca -strict -2 -b:a 48k
# At 8 kHz, ffmpeg reads its own transport stream of DTS back as MP3.
make dts.ts 0.5 16000 stereo "$stereo" -c:a dca -strict -2 -b:a 96k
# Vorbis from libvorbis's encoder (vorbis-tools' oggenc), in Ogg and copied into Matroska; FLAC
# in Ogg. Two seconds, so the Vorbis audio spans two pages: ffmpeg trims a stream of one audio
# page differently from libvorbis (docs/observations/vorbis-decoding.md).
make vorbis.wav 2 22050 stereo "$stereo" -c:a pcm_s16le -bitexact
oggenc -Q --serial 5 -q 3 -o vorbis.ogg vorbis.wav
rm vorbis.wav
ffmpeg $quiet -i vorbis.ogg -c copy -bitexact vorbis.mka
make flac.oga 0.5 8000 stereo "$stereo" -c:a flac -sample_fmt s16 -bitexact
make mp3.mp3 0.5 32000 stereo "$stereo" -c:a libmp3lame -b:a 64k
make mp3.mka 0.5 32000 stereo "$stereo" -c:a libmp3lame -b:a 64k
make mp3.mp4 0.5 32000 stereo "$stereo" -c:a libmp3lame -b:a 64k
# MP2 (ffmpeg's Layer II encoder): raw, and in Matroska, MP4 and a transport stream.
make mp2.mp2 0.5 48000 stereo "$stereo" -c:a mp2 -b:a 128k
make mp2.mka 0.5 48000 stereo "$stereo" -c:a mp2 -b:a 128k
make mp2.mp4 0.5 48000 stereo "$stereo" -c:a mp2 -b:a 128k
make mp2.ts 0.5 48000 stereo "$stereo" -c:a mp2 -b:a 128k
# MP3 in transport streams: MPEG-1 audio (stream type 0x03) at 32 kHz, MPEG-2 audio (0x04) at
# 22.05 kHz, as ffmpeg's muxer types them.
make mp3.ts 0.5 32000 stereo "$stereo" -c:a libmp3lame -b:a 64k
make mp3-22k.ts 0.5 22050 mono "$(tone 440 0.5)" -c:a libmp3lame -b:a 32k
# MP3 below 32 kHz in MP4, whose object type (0x69, MPEG-2 audio) differs from MP3's at 32 kHz
# and above (0x6B). Its samples are checked apart from reference.txt.
make mp3-22k.mp4 0.5 22050 mono "$(tone 440 0.5)" -c:a libmp3lame -b:a 32k
# AAC LC: raw (ADTS) in 5.1, and stereo in MP4 (ffmpeg's encoder and Apple's AudioToolbox
# through ffmpeg, whose edit lists start 1,024 and 2,112 samples in), Matroska and a transport
# stream.
make aac.aac 0.5 32000 5.1 "$surround" -c:a aac -b:a 192k
make aac.m4a 0.5 8000 stereo "$stereo" -c:a aac -b:a 16k
make aac-apple.m4a 0.5 44100 stereo "$stereo" -c:a aac_at -b:a 64k
make aac.mka 0.5 44100 stereo "$stereo" -c:a aac -b:a 64k
make aac.ts 0.5 44100 stereo "$stereo" -c:a aac -b:a 64k
# ALAC: 5.1 in MP4 and stereo in Matroska from ffmpeg's encoder, and stereo in MP4 from Apple's
# through ffmpeg, whose last frame both decoders refuse.
make alac.m4a 0.5 8000 5.1 "$surround" -c:a alac
make alac.mka 0.5 8000 stereo "$stereo" -c:a alac
make alac-apple.m4a 0.5 8000 stereo "$stereo" -c:a alac_at
# WavPack from ffmpeg's encoder: 16-bit 5.1 in its own file, a run of blocks a frame; stereo in
# Matroska; and stereo floats.
make wavpack.wv 0.5 8000 5.1 "$surround" -c:a wavpack -sample_fmt s16p
make wavpack.mka 0.5 8000 stereo "$stereo" -c:a wavpack -sample_fmt s16p
make wavpack-float.wv 0.5 8000 stereo "$stereo" -c:a wavpack
# TrueHD from ffmpeg's encoder: raw, and copied into Matroska and MP4. (ffmpeg doesn't find the
# stream again in a transport stream it writes this short.)
make truehd.thd 0.5 48000 stereo "$stereo" -c:a truehd -strict -2 -sample_fmt s16p -f truehd
for container in mka mp4; do
  ffmpeg $quiet -f truehd -i truehd.thd -c copy -strict -2 "truehd.$container"
done
# DTS-HD Master Audio streams pieria-dts's tests/files/xll.py writes (lossless alone, and over
# a lossy core), copied into Matroska and MP4.
for name in xll-16bit xll-core; do
  for container in mka mp4; do
    ffmpeg $quiet -f dts -i "../../../pieria-dts/tests/files/$name.dtshd" -c copy -bitexact \
      "$name.$container"
  done
done
# The one over the core with its second frame lost, its timestamps left as they were.
ffmpeg $quiet -f dts -i ../../../pieria-dts/tests/files/xll-core.dtshd -c copy \
  -bsf:a 'noise=drop=eq(n\,1)' -bitexact xll-core-lost.mka
# Stereo after ac3.ac3's 5.1: a stream whose layout changes, put together by the tests.
make ac3-stereo.ac3 0.5 32000 stereo "$stereo" -c:a ac3 -b:a 64k
# Opus from libopus's encoder through ffmpeg: stereo in Ogg, Matroska and MP4, mono in WebM,
# 5.1 (mapping family 1) in Ogg and a transport stream, and stereo as two mono streams of
# mapping family 255 in Matroska and four in Ogg. (ffmpeg's ebur128 counts every channel of a
# family 255 track at weight 1, not as its default layout for their number:
# docs/observations/opus-in-containers.md.)
make opus.opus 0.5 48000 stereo "$stereo" -c:a libopus -b:a 64k
make opus.mka 0.5 48000 stereo "$stereo" -c:a libopus -b:a 64k
make opus.mp4 0.5 48000 stereo "$stereo" -c:a libopus -b:a 64k
make opus.webm 0.5 48000 mono "$(tone 440 0.5)" -c:a libopus -b:a 32k
make opus-5.1.opus 0.5 48000 5.1 "$surround" -c:a libopus -b:a 128k
make opus-5.1.ts 0.5 48000 5.1 "$surround" -c:a libopus -b:a 128k
make opus-255.mka 0.5 48000 stereo "$stereo" -c:a libopus -mapping_family 255 -b:a 64k
make opus-255-four.opus 0.5 48000 4.0 "$four" -c:a libopus -mapping_family 255 -b:a 64k
# HE-AAC from Apple's encoder through ffmpeg (ffmpeg's own has no SBR): raw, in MP4 (whose edit
# list skips 2,112 samples), Matroska, and a mono core in a transport stream.
make aac-he.aac 0.5 44100 stereo "$stereo" -c:a aac_at -profile:a 4 -b:a 32k
make aac-he.m4a 0.5 44100 stereo "$stereo" -c:a aac_at -profile:a 4 -b:a 32k
make aac-he.mka 0.5 44100 stereo "$stereo" -c:a aac_at -profile:a 4 -b:a 32k
make aac-he-mono.ts 0.5 44100 mono "$(tone 440 0.5)" -c:a aac_at -profile:a 4 -b:a 32k
# HE-AACv2 (a mono core with SBR and parametric stereo) from the same encoder: raw, in MP4,
# Matroska and a transport stream.
make aac-hev2.aac 0.5 44100 stereo "$stereo" -c:a aac_at -profile:a 28 -b:a 24k
make aac-hev2.m4a 0.5 44100 stereo "$stereo" -c:a aac_at -profile:a 28 -b:a 24k
make aac-hev2.mka 0.5 44100 stereo "$stereo" -c:a aac_at -profile:a 28 -b:a 24k
make aac-hev2.ts 0.5 44100 stereo "$stereo" -c:a aac_at -profile:a 28 -b:a 24k
# AAC from Apple's own encoder and MP4 writer (afconvert), which notes the encoder's priming
# and padding in an iTunSMPB item instead of an edit list: LC, HE-AAC in stereo and with a
# mono core, and HE-AACv2. Made again, they differ only in their creation times.
apple() {
  target=$1 source_rate=$2 source_layout=$3 source_exprs=$4
  shift 4
  make apple.wav 0.5 "$source_rate" "$source_layout" "$source_exprs" -c:a pcm_s16le
  afconvert -f m4af "$@" apple.wav "$target"
  rm apple.wav
}
apple aac-apple-lc.m4a 44100 stereo "$stereo" -d aac@44100 -b 96000
apple aac-apple-he.m4a 48000 stereo "$stereo" -d aach -b 48000
apple aac-apple-he-mono.m4a 44100 mono "$(tone 440 0.5)" -d aach -b 32000
apple aac-apple-hev2.m4a 44100 stereo "$stereo" -d aacp -b 32000
# Apple's LC again, as ffmpeg copies it: fragmented, and twice in one movie. ffmpeg writes edit
# lists and no note, so the script below takes the edit lists out and puts Apple's note back:
# after the second track, which ffmpeg trims by it and leaves the first alone, and in the
# fragmented movie, where ffmpeg drops its priming alone.
ffmpeg $quiet -i aac-apple-lc.m4a -c copy -movflags frag_keyframe+empty_moov+default_base_moof \
  -bitexact aac-apple-lc-frag.m4a
ffmpeg $quiet -i aac-apple-lc.m4a -i aac-apple-lc.m4a -map 0:a -map 1:a -c copy -bitexact \
  aac-apple-lc-two.m4a
python3 - aac-apple-lc.m4a aac-apple-lc-frag.m4a aac-apple-lc-two.m4a <<'PY'
import struct, sys
def atoms(d):
    i = 0
    while i + 8 <= len(d):
        n, kind = struct.unpack(">I4s", d[i:i + 8])
        yield kind, d[i + 8:i + n]
        i += n
def atom(kind, body):
    return struct.pack(">I4s", len(body) + 8, kind) + body
note = [body for kind, body in atoms(open(sys.argv[1], "rb").read()) if kind == b"moov"][0]
note = [atom(kind, body) for kind, body in atoms(note) if kind == b"udta"][0]
for name in sys.argv[2:]:
    out = b""
    for kind, body in atoms(open(name, "rb").read()):
        if kind == b"moov":
            kept = [atom(k, b"".join(atom(a, c) for a, c in atoms(b) if a != b"edts"))
                    if k == b"trak" else atom(k, b) for k, b in atoms(body) if k != b"udta"]
            body = b"".join(kept) + note
        out += atom(kind, body)
    open(name, "wb").write(out)
PY
# What Pieria doesn't decode, PCM in MP4's own sample entry and HE-AAC (SBR) with more than two
# channels: refused.
make aac-he-5.1.aac 0.5 48000 5.1 "$surround" -c:a aac_at -profile:a 4 -b:a 96k
# AAC in quad, which no channel configuration gives: ffmpeg's encoder writes a program
# configuration into the config in MP4 and Matroska, and into the first frame in ADTS; told not
# to use noise bands, as noise can't be compared sample by sample. Then
# aac-program.txt, ffmpeg's decode of each in the order the program lists the channels, laid out
# as aac-he.txt is.
make aac-quad.aac 0.5 32000 quad "$four" -c:a aac -b:a 128k -aac_pns 0
make aac-quad.m4a 0.5 32000 quad "$four" -c:a aac -b:a 128k -aac_pns 0
make aac-quad.mka 0.5 32000 quad "$four" -c:a aac -b:a 128k -aac_pns 0
python3 - <<'PY'
import array, math, subprocess, sys
lines = []
for name in ["aac-quad.aac", "aac-quad.m4a", "aac-quad.mka"]:
    n = int(subprocess.run(["ffprobe", "-v", "error", "-show_entries", "stream=channels", "-of",
                            "csv=p=0", name], capture_output=True, check=True, text=True).stdout)
    out = subprocess.run(["ffmpeg", "-v", "error", "-channel_order", "coded", "-i", name, "-f",
                          "f32le", "-"], capture_output=True, check=True).stdout
    samples = array.array("f")
    samples.frombytes(out)
    if sys.byteorder != "little":
        samples.byteswap()
    length = len(samples) // n
    for c in range(n):
        ch = samples[c::n]
        rms = math.sqrt(sum(s * s for s in ch) / length)
        points = [ch[i * (length - 1) // 47] for i in range(48)]
        lines.append(" ".join([name, str(c), "32000", str(length), "%.9g" % rms]
                              + ["%.9g" % s for s in points]))
with open("aac-program.txt", "w") as f:
    f.write("\n".join(lines) + "\n")
PY
# AAC in channel configurations 11 and 12, which only an AudioSpecificConfig carries: 6.1 from
# Apple's encoder (11) and 7.1 from ffmpeg's (12), in MP4 and Matroska. Then
# aac-configurations.txt, ffmpeg's decode of each in coded order, laid out as aac-program.txt.
seven="$surround|$(tone 1300 0.25)"
make aac-6.1-apple.m4a 0.5 32000 6.1 "$seven" -c:a aac_at -b:a 192k
make aac-6.1-apple.mka 0.5 32000 6.1 "$seven" -c:a aac_at -b:a 192k
make aac-7.1.m4a 0.5 32000 7.1 "$seven|$(tone 1500 0.2)" -c:a aac -b:a 192k -aac_pns 0
make aac-7.1.mka 0.5 32000 7.1 "$seven|$(tone 1500 0.2)" -c:a aac -b:a 192k -aac_pns 0
python3 - <<'PY'
import array, math, subprocess, sys
lines = []
for name in ["aac-6.1-apple.m4a", "aac-6.1-apple.mka", "aac-7.1.m4a", "aac-7.1.mka"]:
    n = int(subprocess.run(["ffprobe", "-v", "error", "-show_entries", "stream=channels", "-of",
                            "csv=p=0", name], capture_output=True, check=True, text=True).stdout)
    out = subprocess.run(["ffmpeg", "-v", "error", "-channel_order", "coded", "-i", name, "-f",
                          "f32le", "-"], capture_output=True, check=True).stdout
    samples = array.array("f")
    samples.frombytes(out)
    if sys.byteorder != "little":
        samples.byteswap()
    length = len(samples) // n
    for c in range(n):
        ch = samples[c::n]
        rms = math.sqrt(sum(s * s for s in ch) / length)
        points = [ch[i * (length - 1) // 47] for i in range(48)]
        lines.append(" ".join([name, str(c), "32000", str(length), "%.9g" % rms]
                              + ["%.9g" % s for s in points]))
with open("aac-configurations.txt", "w") as f:
    f.write("\n".join(lines) + "\n")
PY
make pcm.mp4 0.5 8000 stereo "$stereo" -c:a pcm_s16le

# AAC in LATM. From ffmpeg's encoder in a transport stream (stream type 0x11), and copied into
# Matroska, which ffmpeg writes as an A_MS/ACM track: the same frames as aac.ts, which ffmpeg
# decodes to the same samples, as the first check below makes sure of. Then pieria-aac's test
# files put into LOAS frames by latm.py, with the config choices docs/observations/aac-latm.md
# tried, carried by ffmpeg into transport streams and Matroska. ffmpeg decodes each to exactly
# the samples it decodes the ADTS file to, as the second check makes sure of, so that file's
# whole decode by ffmpeg is the reference. The exception is the subframes file, of which ffmpeg
# decodes one frame.
make aac-latm.ts 0.5 44100 stereo "$stereo" -c:a aac -b:a 64k -mpegts_flags latm
ffmpeg $quiet -i aac-latm.ts -c copy aac-latm.mka
for file in aac-latm.ts aac-latm.mka; do
  ffmpeg -v error -i aac.ts -f f32le - > want.f32
  ffmpeg -v error -i "$file" -f f32le - > got.f32
  cmp -s want.f32 got.f32 || { echo "ffmpeg decodes $file unlike aac.ts"; exit 1; }
done
rm want.f32 got.f32
aac=../../../pieria-aac/tests/files
latm() {
  out=$1 source=$2
  shift 2
  python3 latm.py "$aac/$source.aac" latm.latm "$@"
  ffmpeg $quiet -f loas -i latm.latm -c copy "$out"
  rm latm.latm
  if [ "$source" != ff-stereo-44k-clicks ]; then
    ffmpeg -v error -i "$aac/$source.aac" -f f32le - > want.f32
    ffmpeg -v error -i "$out" -f f32le - > got.f32
    cmp -s want.f32 got.f32 || { echo "ffmpeg decodes $out unlike $source.aac"; exit 1; }
    rm want.f32 got.f32
  fi
}
latm latm-he-v1.ts at-he-stereo-48k-clicks version=1 asc_pad=5 every=4 late=2 other=16 \
  crc=1 short=2
latm latm-he-explicit.mka at-he-stereo-48k-clicks explicit=3 every=3
latm latm-hev2-fixed.ts at-hev2-stereo-44k-sine fixed=1
latm latm-he-mono.ts at-he-mono-44k-chirp late=1 every=5
latm latm-he-mono.mka at-he-mono-44k-chirp late=1 every=5
latm latm-lc.ts ff-mono-8k-sine version=1 every=2
latm latm-subframes.ts ff-stereo-44k-clicks subframes=1
# A Matroska track whose stored config carries the SBR extension saying there's none, where
# the elements' version 0 configs can't: the same stream. ffmpeg decodes it whole.
python3 latm.py "$aac/ff-stereo-44k-clicks.aac" latm-stored.mka every=5 late=2 \
  stored=121056e500
ffmpeg -v error -i "$aac/ff-stereo-44k-clicks.aac" -f f32le - > want.f32
ffmpeg -v error -i latm-stored.mka -f f32le - > got.f32
cmp -s want.f32 got.f32 || { echo "ffmpeg decodes latm-stored.mka unlike its ADTS"; exit 1; }
rm want.f32 got.f32
# A stream whose config changes, mono at 8000 Hz then at 16000 Hz, which ffmpeg decodes
# whole, changing its rate.
python3 latm.py "$aac/ff-mono-8k-sine.aac" first.latm
python3 latm.py "$aac/ff-mono-16k-clicks.aac" second.latm
cat first.latm second.latm > change.latm
ffmpeg $quiet -f loas -i change.latm -c copy latm-change.ts
rm first.latm second.latm change.latm
# aac-latm.ts as DVB's private data (stream type 0x06), without descriptors and with DVB's AAC
# descriptor (profile and level 0x58), which ffprobe names aac_latm by their frames, and which
# ffmpeg decodes as it decodes aac-latm.ts.
python3 stream_type.py aac-latm.ts latm-private.ts 0x06 ""
python3 stream_type.py aac-latm.ts latm-dvb-aac.ts 0x06 7c0158
ffmpeg -v error -i aac-latm.ts -f f32le - > want.f32
for file in latm-private.ts latm-dvb-aac.ts; do
  ffmpeg -v error -i "$file" -f f32le - > got.f32
  cmp -s want.f32 got.f32 || { echo "ffmpeg decodes $file unlike aac-latm.ts"; exit 1; }
done
rm want.f32 got.f32
# Damaged copies of three of these files, and the frames ffmpeg keeps of each.
python3 latm_damage.py
ffmpeg $quiet -i "$aac/ff-mono-8k-sine.aac" -f f32le latm-lc-ffmpeg.f32

# One line per file Pieria decodes: its name; the samples per channel ffmpeg decodes, which
# its filters are fed; and its ebur128 filter's integrated loudness (LUFS), true peak and sample
# peak (fractions of full scale).
: > reference.txt
for file in flac.flac flac.mka flac.mp4 pcm.wav pcm-rf64.wav pcm.aiff pcm-float.aifc pcm.mka \
  pcm-four.mka pcm.mov pcm-in24.mov pcm.m2ts ac3.ac3 ac3.mka ac3.mp4 ac3.ts eac3.eac3 \
  eac3.mka eac3.mp4 eac3.ts dts.dts dts.mka dts.mp4 dts.ts vorbis.ogg vorbis.mka flac.oga \
  mp3.mp3 mp3.mka mp3.mp4 mp3.ts mp3-22k.ts mp2.mp2 mp2.mka mp2.mp4 mp2.ts aac.aac aac.m4a aac-apple.m4a aac.mka aac.ts \
  aac-he.aac aac-he.m4a aac-he.mka aac-he-mono.ts aac-apple-lc.m4a aac-apple-he.m4a \
  aac-apple-he-mono.m4a aac-apple-lc-frag.m4a aac-apple-lc-two.m4a aac-hev2.aac aac-hev2.m4a \
  aac-hev2.mka aac-hev2.ts aac-apple-hev2.m4a alac.m4a alac.mka alac-apple.m4a wavpack.wv wavpack.mka wavpack-float.wv opus.opus opus.mka \
  opus.mp4 opus.webm opus-5.1.opus opus-5.1.ts opus-255.mka opus-255-four.opus truehd.thd \
  truehd.mka truehd.mp4; do
  # ffmpeg doesn't recognise a raw TrueHD stream this short unless told.
  given=
  case $file in *.thd) given='-f truehd' ;; esac
  samples=$(ffmpeg -hide_banner -loglevel error $given -i "$file" -map 0:a:0 -f s32le - | wc -c)
  channels=$(ffprobe -v error $given -select_streams a:0 -show_entries stream=channels -of default=nw=1:nk=1 "$file" | head -n 1)
  ebur128=$(ffmpeg -hide_banner -nostats -loglevel error $given -i "$file" -map 0:a:0 \
    -af 'ebur128=peak=true+sample:metadata=1,ametadata=print:file=-' -f null - |
    awk -F= '
      /^lavfi.r128.I=/ { i = $2 }
      /^lavfi.r128.true_peak=/ { tp = $2 }
      /^lavfi.r128.sample_peak=/ { sp = $2 }
      END { print i, tp, sp }')
  echo "$file $((samples / 4 / channels)) $ebur128" >> reference.txt
done

# The HE-AAC and HE-AACv2 files and Apple's LC as ffmpeg decodes them, for comparing samples: one line per
# file and channel, its rate, its samples per channel, their RMS and 48 of them taken evenly
# from first to last.
python3 - <<'PY'
import array, math, subprocess, sys
lines = []
for name in ["aac-he.aac", "aac-he.m4a", "aac-he.mka", "aac-he-mono.ts", "aac-apple-lc.m4a",
             "aac-apple-he.m4a", "aac-apple-he-mono.m4a", "aac-hev2.aac", "aac-hev2.m4a",
             "aac-hev2.mka", "aac-hev2.ts", "aac-apple-hev2.m4a"]:
    def probe(field):
        return int(subprocess.run(["ffprobe", "-v", "error", "-select_streams", "a:0",
                                   "-show_entries", "stream=" + field, "-of",
                                   "default=nw=1:nk=1", name], capture_output=True,
                                  check=True, text=True).stdout.split()[0])
    rate, n = probe("sample_rate"), probe("channels")
    out = subprocess.run(["ffmpeg", "-v", "error", "-i", name, "-map", "0:a:0", "-f", "f32le",
                          "-"], capture_output=True, check=True).stdout
    samples = array.array("f")
    samples.frombytes(out)
    if sys.byteorder != "little":
        samples.byteswap()
    length = len(samples) // n
    for c in range(n):
        ch = samples[c::n]
        rms = math.sqrt(sum(s * s for s in ch) / length)
        points = [ch[i * (length - 1) // 47] for i in range(48)]
        lines.append(" ".join([name, str(c), str(rate), str(length), "%.9g" % rms]
                              + ["%.9g" % s for s in points]))
with open("aac-he.txt", "w") as f:
    f.write("\n".join(lines) + "\n")
PY

# AAC at 88.2 kHz in MP4, 10,849 samples: ffmpeg writes half the rate (44,100) into the sample
# description, whose field holds 16 bits, and the whole rate as the track's time scale.
make aac-88200.m4a 0.123 88200 mono "$(tone 440 0.5)" -c:a aac -b:a 64k

# AC-3 at 48 kHz in MP4, its times put at a 90 kHz time scale (every tick count times 1.875):
# the description still says 48,000, which counts, as 90,000 halved is no 16-bit rate it stands
# for. ffmpeg decodes 24,000 samples from it, as from the file before.
make ac3-90k.mp4 0.5 48000 stereo "$stereo" -c:a ac3 -b:a 64k
python3 - ac3-90k.mp4 <<'PY'
import struct, sys
path = sys.argv[1]
d = bytearray(open(path, "rb").read())
def scale(at):
    v = struct.unpack_from(">I", d, at)[0]
    assert v * 15 % 8 == 0
    struct.pack_into(">I", d, at, v * 15 // 8)
def walk(start, end):
    i = start
    while i + 8 <= end:
        n, kind = struct.unpack_from(">I4s", d, i)
        body = i + 8
        if kind in (b"moov", b"trak", b"mdia", b"minf", b"stbl", b"edts"):
            walk(body, i + n)
        elif kind in (b"mvhd", b"mdhd"):
            scale(body + 12)
            scale(body + 16)
        elif kind == b"tkhd":
            scale(body + 20)
        elif kind == b"elst":
            for e in range(struct.unpack_from(">I", d, body + 4)[0]):
                scale(body + 8 + 12 * e)
                scale(body + 12 + 12 * e)
        elif kind == b"stts":
            for e in range(struct.unpack_from(">I", d, body + 4)[0]):
                scale(body + 12 + 8 * e)
        i += n
walk(0, len(d))
open(path, "wb").write(d)
PY

# The same at 96 kHz, 11,851 samples: the description says 48,000.
make aac-96000.m4a 0.12345 96000 mono "$(tone 440 0.5)" -c:a aac -b:a 64k

# Windows (`each_block_from`, `pieria pcm`): a ramp at 4,410 Hz whose every sample is its place
# in the stream (from -15000, rising by one, back to -15000 after 30000), in FLAC frames of 512
# samples, in Matroska with a cluster and cue every second and in MP4, so a block's first sample
# says where it sits. The MP4 file is encoded again rather than copied, as a copy would take
# Matroska's times in milliseconds for its own.
ramp='aevalsrc=exprs=(mod(n\,30000)-15000)/32768:s=4410:d=5'
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$ramp" -c:a flac -sample_fmt s16 -compression_level 12 \
  -frame_size 512 -cluster_time_limit 1000 pcm-ramp.mka
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$ramp" -c:a flac -sample_fmt s16 -compression_level 12 \
  -frame_size 512 pcm-ramp.mp4
# What ffmpeg writes for Melete's windows of the MP4 file (-ss FROM -t LENGTH before -i): each
# line the window, the samples at 4,410 Hz and the first, and the samples resampled to 3 kHz.
for window in 0:1 1.25:2.5 2.345:1.234 4.5:5; do
  from=${window%:*} length=${window#*:}
  window() {
    ffmpeg -nostdin -loglevel error -ss "$from" -t "$length" -i pcm-ramp.mp4 -map 0:a:0 "$@" \
      -f s16le -
  }
  samples=$(($(window | wc -c) / 2))
  first=$(window | od -An -td2 -N2 | tr -d ' ')
  resampled=$(($(window -ar 3000 | wc -c) / 2))
  echo "$from $length $samples $first $resampled"
done > pcm-windows.txt

# Lossy windows through a seek: five seconds of a gliding tone as AAC and as Opus in Matroska,
# a cluster and cue every second, timed as ffmpeg times them (AAC's priming before 0, Opus's
# delay in milliseconds that round).
glide='aevalsrc=0.3*sin(2*PI*(200*t+40*t*t)):s=48000:d=5'
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$glide" -c:a aac -b:a 32k -cluster_time_limit 1000 window-aac.mka
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$glide" -c:a libopus -b:a 24k -cluster_time_limit 1000 window-opus.mka
# The MP4 ramp starting half a second late, by an empty edit.
# shellcheck disable=SC2086
ffmpeg $quiet -itsoffset 0.5 -i pcm-ramp.mp4 -c copy pcm-ramp-late.mp4
# The AAC glide half a second after a picture, so its frames start off the stream's grid.
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "testsrc2=size=32x32:rate=4:duration=6" -f lavfi -itsoffset 0.5 \
  -i "$glide" -c:v libx264 -g 4 -c:a aac -b:a 32k -cluster_time_limit 1000 window-aac-late.mkv
# The ramp and the glide in AVI, which stores no times: PCM counted in samples, MP3 a frame a chunk.
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$ramp" -c:a pcm_s16le pcm-ramp.avi
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$glide" -c:a libmp3lame -b:a 32k mp3-glide.avi

# Vorbis from ffmpeg's own encoder in Matroska, with a CodecDelay of the 1,024 samples its first
# packet stands for, and AAC in a fragmented movie written after its first fragment
# (`delay_moov`), whose edit starts at the encoder's 1,024 samples and lasts 0, as its length
# isn't known yet. Without the encoder's noise bands: what a decoder fills those with is its own
# choice. delays.txt holds ffmpeg's decode of each: its name and 47 of the first channel's
# samples, one in 234.
make vorbis-delay.mka 0.5 22050 stereo "$stereo" -c:a vorbis -strict -2 -bitexact
make aac-delay-moov.mp4 0.5 22050 mono "$(tone 440 0.5)" -c:a aac -b:a 32k \
  -aac_pns 0 -movflags frag_keyframe+delay_moov -bitexact
python3 - vorbis-delay.mka 2 aac-delay-moov.mp4 1 > delays.txt <<'PY'
import array, subprocess, sys
for name, channels in zip(sys.argv[1::2], map(int, sys.argv[2::2])):
    out = subprocess.run(["ffmpeg", "-v", "error", "-i", name, "-f", "f32le", "-"],
                         capture_output=True, check=True).stdout
    first = array.array("f", out)[::channels]
    print(name, *("%.9g" % first[i * 234] for i in range(47)))
PY
