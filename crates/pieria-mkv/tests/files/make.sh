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
