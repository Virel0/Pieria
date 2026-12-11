#!/bin/sh
# Makes the Matroska and WebM test files in this folder, with ffmpeg run as a black box. Each
# holds a second of generated picture and tone and two made-up subtitle lines: nothing from a
# real library. Run it from this folder; the files are committed, so this is only needed to
# change them. ffmpeg's version changes the bytes but not what the tests read.
set -eu

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
subs="$work/subs.srt"
chapters="$work/chapters.txt"
notes="$work/notes.txt"
cat > "$subs" <<'EOF'
1
00:00:00,000 --> 00:00:00,500
First line

2
00:00:00,500 --> 00:00:01,000
Second line
EOF
cat > "$chapters" <<'EOF'
;FFMETADATA1
[CHAPTER]
TIMEBASE=1/1000
START=0
END=500
title=Opening
[CHAPTER]
TIMEBASE=1/1000
START=500
END=1000
title=Ending
EOF
printf 'A made-up attachment.\n' > "$notes"

picture='testsrc2=size=64x48:rate=24:duration=1'
tone='sine=frequency=440:sample_rate=48000:duration=1'
quiet='-hide_banner -loglevel error -y -bitexact'

# H.264, AAC and SubRip, with languages, names and flags set, two chapters and an attachment.
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$picture" -f lavfi -i "$tone" -i "$subs" -i "$chapters" \
  -map 0 -map 1 -map 2 -map_chapters 3 \
  -attach "$notes" -metadata:s:t mimetype=text/plain \
  -c:v libx264 -preset ultrafast -crf 40 \
  -c:a aac -b:a 32k -ac 2 \
  -c:s srt \
  -metadata:s:a:0 language=fra -metadata:s:a:0 title=Stereo \
  -metadata:s:s:0 language=jpn -disposition:s:0 forced \
  h264-aac-srt.mkv

# AV1 and Opus in WebM.
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$picture" -f lavfi -i "$tone" \
  -c:v libsvtav1 -preset 12 -crf 60 -svtav1-params log-level=0 \
  -c:a libopus -b:a 24k \
  av1-opus.webm

# 10-bit HEVC marked as HDR10: BT.2020 primaries and matrix, PQ transfer, limited range.
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$picture" \
  -vf setparams=color_primaries=bt2020:color_trc=smpte2084:colorspace=bt2020nc:range=tv \
  -c:v libx265 -preset ultrafast -crf 40 -pix_fmt yuv420p10le -x265-params log-level=error:info=0 \
  hevc-hdr10.mkv

# 10-bit HEVC with HDR10's mastering display and light levels, chroma siting, a stereo mode and a
# rotation. x265 puts the mastering display and light levels in the stream; decoding that and
# encoding again has ffmpeg write them as Matroska's MasteringMetadata, MaxCLL and MaxFALL, and
# the rotation as a Projection's roll.
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$picture" \
  -vf setparams=color_primaries=bt2020:color_trc=smpte2084:colorspace=bt2020nc:range=tv \
  -c:v libx265 -preset ultrafast -crf 40 -pix_fmt yuv420p10le \
  -x265-params 'log-level=error:info=0:master-display=G(13250,34500)B(7500,3000)R(34000,16000)WP(15635,16450)L(10000000,1):max-cll=1000,400' \
  -f hevc "$work/mastering.hevc"
# shellcheck disable=SC2086
ffmpeg $quiet -noautorotate -display_rotation:v 90 -i "$work/mastering.hevc" \
  -c:v libx265 -preset ultrafast -crf 40 -pix_fmt yuv420p10le -x265-params log-level=error:info=0 \
  -chroma_sample_location topleft -metadata:s:v:0 stereo_mode=top_bottom \
  hevc-mastering.mkv

# VP9 with HDR10+ metadata, which ffmpeg writes as a block addition of each block (BlockAddID 4,
# ITU-T T.35) with its BlockAdditionMapping. x265 puts made-up HDR10+ metadata, read from a
# JSON file in its input format, in an HEVC stream; decoding that and encoding to VP9 carries it
# over.
python3 -I - "$work/hdr10plus.json" <<'PY'
import json, sys
scene = lambda i: {
    "BezierCurveData": {"Anchors": [256, 512, 768] + [1023] * 6, "KneePointX": 0, "KneePointY": 0},
    "LuminanceParameters": {
        "AverageRGB": 1000,
        "LuminanceDistributions": {
            "DistributionIndex": [1, 5, 10, 25, 50, 75, 90, 95, 99],
            "DistributionValues": [0, 10, 100, 1000, 2000, 3000, 4000, 5000, 9000],
        },
        "MaxScl": [10000, 10000, 10000],
    },
    "NumberOfWindows": 1, "TargetedSystemDisplayMaximumLuminance": 400,
    "SceneFrameIndex": i, "SceneId": 0, "SequenceFrameIndex": i,
}
with open(sys.argv[1], "w") as f:
    json.dump({"JSONInfo": {"HDR10plusProfile": "B", "Version": "1.0"},
               "SceneInfo": [scene(i) for i in range(24)],
               "SceneInfoSummary": {"SceneFirstFrameIndex": [0], "SceneFrameNumbers": [24]},
               "ToolInfo": {"Tool": "make.sh", "Version": "1"}}, f)
PY
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$picture" \
  -c:v libx265 -preset ultrafast -crf 40 -pix_fmt yuv420p10le \
  -x265-params "log-level=error:info=0:colorprim=bt2020:transfer=smpte2084:colormatrix=bt2020nc:dhdr10-info=$work/hdr10plus.json" \
  -f hevc "$work/hdr10plus.hevc"
# shellcheck disable=SC2086
ffmpeg $quiet -i "$work/hdr10plus.hevc" \
  -c:v libvpx-vp9 -profile:v 2 -pix_fmt yuv420p10le -deadline realtime -cpu-used 8 -crf 50 -b:v 0 \
  vp9-hdr10plus.webm

# VP9 with an alpha channel, which ffmpeg writes as a block addition of each block (BlockAddID 1).
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$picture,format=yuva420p" \
  -c:v libvpx-vp9 -deadline realtime -cpu-used 8 -crf 50 -b:v 0 \
  vp9-alpha.webm

# Two subtitle tracks compressed with zlib, as older mkvmerge versions wrote them by default:
# SubRip with its frames compressed, and ASS with its frames and its header (the codec private
# data) compressed. ffmpeg doesn't write compressed tracks, so the file is put together here,
# element by element from RFC 9559, with Python's zlib module compressing.
python3 -I - <<'PY'
import struct, zlib

def el(id_hex, body):
    # An element: its ID, an eight-byte size (0x01 and seven bytes), and its body.
    return bytes.fromhex(id_hex) + b"\x01" + len(body).to_bytes(7, "big") + body

def uint(id_hex, value):
    return el(id_hex, value.to_bytes(max(1, (value.bit_length() + 7) // 8), "big"))

def text(id_hex, value):
    return el(id_hex, value.encode())

def block(track, ms, duration, frame):
    # A BlockGroup: a Block (track number, timestamp, no flags, the frame) and its duration.
    body = bytes([0x80 | track]) + struct.pack(">hB", ms, 0) + frame
    return el("A0", el("A1", body) + uint("9B", duration))

def track(number, uid, codec, scope, private=b""):
    encoding = el("6240", uint("5031", 0) + uint("5032", scope) + uint("5033", 0)
                  + el("5034", uint("4254", 0)))
    body = (uint("D7", number) + uint("73C5", uid) + uint("83", 17) + text("86", codec)
            + text("22B59C", "eng") + el("6D80", encoding))
    if private:
        body += el("63A2", zlib.compress(private, 9) if scope & 2 else private)
    return el("AE", body)

ass_header = (
    "[Script Info]\nScriptType: v4.00+\nPlayResX: 384\nPlayResY: 288\n\n"
    "[V4+ Styles]\nFormat: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, "
    "OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, "
    "Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n"
    "Style: Default,Arial,16,&Hffffff,&Hffffff,&H0,&H0,0,0,0,0,100,100,0,0,1,1,0,2,10,10,10,0\n\n"
    "[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n"
).encode()
lines = [(0, 500, "First line"), (500, 500, "Second line")]

header = el("1A45DFA3", uint("4286", 1) + uint("42F7", 1) + uint("42F2", 4) + uint("42F3", 8)
            + text("4282", "matroska") + uint("4287", 4) + uint("4285", 2))
info = el("1549A966", uint("2AD7B1", 1_000_000) + text("4D80", "make.sh")
          + text("5741", "make.sh") + el("4489", struct.pack(">d", 1000.0)))
tracks = el("1654AE6B", track(1, 1, "S_TEXT/UTF8", 1)
            + track(2, 2, "S_TEXT/ASS", 3, ass_header))
blocks = b""
for i, (start, duration, line) in enumerate(lines):
    blocks += block(1, start, duration, zlib.compress(line.encode(), 9))
    ass = f"{i},0,Default,,0,0,0,,{line}".encode()
    blocks += block(2, start, duration, zlib.compress(ass, 9))
cluster = el("1F43B675", uint("E7", 0) + blocks)
with open("zlib-subs.mkv", "wb") as f:
    f.write(header + el("18538067", info + tracks + cluster))
PY

# What ffmpeg doesn't write, put together here element by element from RFC 9559: a segment linked
# to the ones before and after it, an ordered chapter played from another segment, tags with
# target type names, a video track's chroma subsampling and an equirectangular projection, and
# subtitle blocks carrying block additions, named by the track's BlockAdditionMapping. The video
# track has no frames: only what describes it is copied.
python3 -I - <<'PY'
import struct

def el(id_hex, body):
    return bytes.fromhex(id_hex) + b"\x01" + len(body).to_bytes(7, "big") + body

def uint(id_hex, value):
    return el(id_hex, value.to_bytes(max(1, (value.bit_length() + 7) // 8), "big"))

def text(id_hex, value):
    return el(id_hex, value.encode())

def double(id_hex, value):
    return el(id_hex, struct.pack(">d", value))

def block(ms, duration, line, additions):
    more = b"".join(el("A6", uint("EE", i) + el("A5", data)) for i, data in additions)
    body = bytes([0x82]) + struct.pack(">hB", ms, 0) + line.encode()
    return el("A0", el("A1", body) + el("75A1", more) + uint("9B", duration))

own, before, after, other = (bytes([n]) * 16 for n in (0x11, 0x22, 0x33, 0x44))
header = el("1A45DFA3", uint("4286", 1) + uint("42F7", 1) + uint("42F2", 4) + uint("42F3", 8)
            + text("4282", "matroska") + uint("4287", 4) + uint("4285", 2))
info = el("1549A966", uint("2AD7B1", 1_000_000) + text("4D80", "make.sh") + text("5741", "make.sh")
          + el("73A4", own) + el("3CB923", before) + el("3EB923", after)
          + el("4489", struct.pack(">d", 1000.0)))
colour = el("55B0", uint("55B3", 1) + uint("55B4", 1) + uint("55B5", 0) + uint("55B6", 0)
            + uint("55B7", 2) + uint("55B8", 1) + uint("55B9", 2))
projection = el("7670", uint("7671", 1) + el("7672", bytes(20))
                + double("7673", 45.0) + double("7674", -10.5))
video = el("AE", uint("D7", 1) + uint("73C5", 1) + uint("83", 1) + text("86", "V_MPEGH/ISO/HEVC")
           + text("22B59C", "und") + el("E0", uint("B0", 64) + uint("BA", 48) + colour + projection))
mapping = el("41E4", uint("41F0", 2) + text("41A4", "Made-up notes") + uint("41E7", 0x6E6F7465))
subs = el("AE", uint("D7", 2) + uint("73C5", 2) + uint("83", 17) + text("86", "S_TEXT/UTF8")
          + text("22B59C", "eng") + uint("55EE", 2) + mapping)
tracks = el("1654AE6B", video + subs)
chapter = lambda uid, start, end, title, more=b"": el("B6", uint("73C4", uid) + uint("91", start)
    + uint("92", end) + more + el("80", text("85", title) + text("437C", "eng")))
chapters = el("1043A770", el("45B9", uint("45BC", 1) + uint("45DD", 1)
    + chapter(1, 0, 500_000_000, "Here")
    + chapter(2, 0, 2_000_000_000, "Elsewhere", el("6E67", other))))
simple = lambda name, value: el("67C8", text("45A3", name) + text("4487", value))
tags = el("1254C367",
    el("7373", el("63C0", uint("68CA", 50) + text("63CA", "MOVIE")) + simple("TITLE", "Linked"))
    + el("7373", el("63C0", uint("68CA", 30) + text("63CA", "SUBTITLE") + uint("63C5", 2))
         + simple("TITLE", "Lines")))
blocks = (block(0, 500, "First line", [(1, b"one"), (2, b"two")])
          + block(500, 500, "Second line", [(2, bytes(range(16)))]))
cluster = el("1F43B675", uint("E7", 0) + blocks)
with open("linked.mkv", "wb") as f:
    f.write(header + el("18538067", info + tracks + chapters + tags + cluster))
PY
