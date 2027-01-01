#!/bin/sh
# Makes the tagged music files the tag tests read, with ffmpeg run as a black box (and Python for
# an ID3v2.3 tag as other taggers write it), a fifth of a second of a tone each; then what
# ffprobe reads of their tags, and of what Melete's music conversion makes of them with ffmpeg
# (`-map 0:a:0 -map_metadata 0 -vn`). Then the VC-1 files the VC-1 tests read: ffmpeg has no
# VC-1 encoder, so Python writes VC-1 headers (SMPTE ST 421:2013) with filler frames, and
# ffmpeg copies them into Matroska and transport streams. Run it from this folder; the files
# are committed, so this is only needed to change them.
set -eu

quiet='-hide_banner -loglevel error -y'
tone='sine=f=440:d=0.2:r=8000'

# Tags as ffmpeg names them, ReplayGain's beside.
set -- -metadata "title=Tone Title" -metadata "artist=Some Artist" -metadata "album=An Album" \
  -metadata "album_artist=Album Artist" -metadata "track=3/12" -metadata "disc=1/2" \
  -metadata "date=2024-05-01" -metadata "genre=Ambient" -metadata "composer=A Composer" \
  -metadata "comment=A comment" -metadata "REPLAYGAIN_TRACK_GAIN=-6.50 dB" \
  -metadata "REPLAYGAIN_TRACK_PEAK=0.988000"
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$tone" -c:a flac "$@" tags.flac
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$tone" -c:a libmp3lame "$@" tags.mp3
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$tone" -c:a aac "$@" tags.m4a
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$tone" -c:a libopus "$@" tags.opus

# Vorbis comments as taggers write them: a name given twice, totals apart, and fields that
# aren't tags (an encoder and a channel mask).
python3 - <<'PY'
import struct
def block(fields):
    vendor = b"tagger"
    out = struct.pack("<I", len(vendor)) + vendor + struct.pack("<I", len(fields))
    for f in fields:
        out += struct.pack("<I", len(f.encode())) + f.encode()
    return out
data = open("tags.flac", "rb").read()
at, blocks = 4, []
while True:
    head = data[at]
    size = int.from_bytes(data[at + 1:at + 4], "big")
    blocks.append((head & 0x7F, data[at + 4:at + 4 + size]))
    at += 4 + size
    if head & 0x80:
        break
fields = ["TITLE=Tone Title", "ARTIST=Some Artist", "ARTIST=Second Artist",
          "ALBUMARTIST=Album Artist", "TRACKNUMBER=3", "TRACKTOTAL=12", "DISCNUMBER=1",
          "DATE=2024", "GENRE=Ambient", "DESCRIPTION=A comment", "COMPILATION=1",
          "REPLAYGAIN_TRACK_GAIN=-6.50 dB", "ENCODER=Some encoder",
          "WAVEFORMATEXTENSIBLE_CHANNEL_MASK=0x4"]
kept = [(0, blocks[0][1]), (4, block(fields))]
out = b"fLaC"
for i, (kind, body) in enumerate(kept):
    out += bytes([kind | (0x80 if i == len(kept) - 1 else 0)]) + len(body).to_bytes(3, "big") + body
open("tags-taggers.flac", "wb").write(out + data[at:])

# ID3v2.3 as taggers write it: Latin-1 and UTF-16 text, the year and day apart, a genre by
# its ID3v1 number, a comment, a compilation flag and ReplayGain in TXXX frames.
def frame(fid, body):
    return fid + struct.pack(">I", len(body)) + b"\0\0" + body
latin = lambda s: b"\0" + s.encode("latin-1")
utf16 = lambda s: b"\1\xff\xfe" + s.encode("utf-16-le")
frames = b"".join([
    frame(b"TIT2", utf16("Tone Title")), frame(b"TPE1", latin("Some Artist")),
    frame(b"TALB", latin("An Album")), frame(b"TPE2", latin("Album Artist")),
    frame(b"TRCK", latin("3/12")), frame(b"TPOS", latin("1/2")),
    frame(b"TYER", latin("2024")), frame(b"TDAT", latin("0305")),
    frame(b"TCON", latin("(26)")), frame(b"COMM", b"\0eng\0A comment"),
    frame(b"TCMP", latin("1")), frame(b"TSSE", latin("Some encoder")),
    frame(b"TXXX", b"\0REPLAYGAIN_TRACK_GAIN\0-6.50 dB"),
])
def syncsafe(n):
    return bytes([(n >> 21) & 0x7F, (n >> 14) & 0x7F, (n >> 7) & 0x7F, n & 0x7F])
mp3 = open("tags.mp3", "rb").read()
skip = 10 + sum((b & 0x7F) << s for b, s in zip(mp3[6:10], (21, 14, 7, 0)))
open("tags-v23.mp3", "wb").write(b"ID3\3\0\0" + syncsafe(len(frames)) + frames + mp3[skip:])
PY

# What ffprobe reads of each file's tags (the format's, and the stream's for Ogg), one
# `NAME=value` a line after the file's name; then of each converted as Melete converts music.
tags() {
  ffprobe -v error -show_entries format_tags:stream_tags -of flat "$1" |
    sed -E -n 's/^(format|streams\.stream\.0)\.tags\.([^=]*)="(.*)"$/\2=\3/p'
}
converted() {
  for source; do
    echo "$source"
    tags "$source"
    for target in flac:flac alac:ipod aac:ipod mp3:mp3 opus:ogg; do
      codec=${target%:*} container=${target#*:}
      [ "$codec" = mp3 ] && codec=libmp3lame
      [ "$codec" = opus ] && codec=libopus
      out=$(mktemp)
      # shellcheck disable=SC2086
      ffmpeg $quiet -i "$source" -map 0:a:0 -map_metadata 0 -vn -c:a "$codec" -f "$container" "$out"
      echo "$source -> ${target%:*}"
      tags "$out"
      rm -f "$out"
    done
  done
}
converted tags.flac tags-taggers.flac tags.mp3 tags-v23.mp3 tags.m4a tags.opus > tags-ffprobe.txt

# Tags in files without a container of their own for them: a WAV file's `INFO` list before its
# sound and, by hand, after sound of an odd length with an ID3v2.3 tag behind it; ffmpeg's RF64
# file; an AIFF file's text chunks, and an ID3v2 tag in its chunk; and a WavPack file's APE tag
# from WavPack's tool, and an ID3v1 tag alone. Then what ffprobe reads, as above.
set -- -metadata "title=Tést 漢字" -metadata "artist=Some Artist" -metadata "album=An Album" \
  -metadata "track=3/12" -metadata "date=2024-05-01" -metadata "genre=Ambient" \
  -metadata "comment=A comment" -metadata "copyright=No one" -metadata "album_artist=Album Artist"
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$tone" -c:a pcm_s16le "$@" tags.wav
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$tone" -c:a pcm_s16le -rf64 always "$@" tags-rf64.wav
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$tone" -c:a pcm_s16be "$@" tags.aiff
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$tone" -c:a pcm_s16be -write_id3v2 1 "$@" tags-id3.aiff
python3 - <<'PY'
import struct
def chunk(name, body, big=False):
    return name + struct.pack(">I" if big else "<I", len(body)) + body + b"\0" * (len(body) % 2)
mp3 = open("tags-v23.mp3", "rb").read()
tag = mp3[:10 + sum((b & 0x7F) << s for b, s in zip(mp3[6:10], (21, 14, 7, 0)))]
body = b"WAVE" + b"".join([
    chunk(b"fmt ", struct.pack("<HHIIHH", 1, 1, 8000, 8000, 1, 8)),
    chunk(b"data", bytes(128 + i % 9 for i in range(1601))),
    chunk(b"LIST", b"INFO" + chunk(b"ISBJ", b"A subject") + chunk(b"IKEY", b"Am\0")),
    chunk(b"id3 ", tag),
])
open("tags-id3.wav", "wb").write(chunk(b"RIFF", body))
PY
plain=$(mktemp -d)
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$tone" -c:a pcm_s16le -bitexact "$plain/plain.wav"
wavpack -q -y -w "Title=Tést 漢字" -w "Artist=Some Artist" -w "Disc=1/2" \
  -w "Track=3/12" -w "Year=2024" -w "REPLAYGAIN_TRACK_GAIN=-6.50 dB" "$plain/plain.wav" -o tags.wv
wavpack -q -y "$plain/plain.wav" -o tags-id3v1.wv
python3 - >> tags-id3v1.wv <<'PY'
import sys
fields = [b"Tone Title".ljust(30), b"Some Artist".ljust(30, b"\0"), b"An Album".ljust(30, b"\0"), b"2024",
          b"A comment".ljust(29, b"\0"), bytes([3, 80])]
sys.stdout.buffer.write(b"TAG" + b"".join(fields))
PY
rm -r "$plain"
converted tags.wav tags-rf64.wav tags-id3.wav tags.aiff tags-id3.aiff tags.wv tags-id3v1.wv \
  > tags-chunks-ffprobe.txt

# VC-1: an Advanced profile byte stream (annex E) of two entry points, each before an I-frame
# and four P-frames, and a Main profile stream serialized as annex L lays it out. The frames
# are a picture type and filler, enough for ffmpeg to copy them, not to decode them.
python3 - <<'PY'
import struct

def pack(fields):
    bits = "".join(format(v, "0%db" % n) for v, n in fields)
    bits += "0" * (-len(bits) % 8)
    return bytes(int(bits[i:i + 8], 2) for i in range(0, len(bits), 8))

def escaped(payload):
    out, zeros = bytearray(), 0
    for b in payload:
        if zeros >= 2 and b <= 3:
            out.append(3)
            zeros = 0
        zeros = zeros + 1 if b == 0 else 0
        out.append(b)
    return bytes(out)

def unit(suffix, fields):
    return b"\0\0\1" + bytes([suffix]) + escaped(pack(fields + [(1, 1)]))

# Advanced, level 1, 4:2:0, 176x144 at most, progressive; a display extension of 176x144,
# 12:11 pixels, 25 frames a second, BT.709 primaries and transfer, BT.601 matrix.
sequence = unit(0x0F, [(3, 2), (1, 3), (1, 2), (0, 3), (31, 5), (0, 1), (87, 12), (71, 12),
                       (0, 1), (0, 1), (0, 1), (0, 1), (1, 1), (0, 1), (1, 1), (175, 14),
                       (143, 14), (1, 1), (2, 4), (1, 1), (0, 1), (2, 8), (1, 4), (1, 1),
                       (1, 8), (1, 8), (6, 8), (0, 1)])
# A closed entry point with the loop filter on and no coded size of its own.
entry = unit(0x0E, [(0, 1), (1, 1), (0, 1), (0, 1), (1, 1), (1, 1), (0, 1), (0, 2), (0, 1),
                    (0, 1), (0, 2), (0, 1), (0, 1), (0, 1)])
# Frames whose picture headers start with PTYPE, 110 for I and 0 for P, then filler.
i_frame = unit(0x0D, [(0b110, 3), (0x5A5A5A, 24)])
p_frame = unit(0x0D, [(0, 1), (0x5A5A5A, 24)])
stream = b""
for gop in range(2):
    stream += (sequence if gop == 0 else b"") + entry + i_frame + p_frame * 4
open("vc1-advanced.vc1", "wb").write(stream)
# The same coded at 176x144 for a display of 320x240 with square pixels, in BT.470 BG's
# primaries, a gamma of 2.2 and BT.601's matrix: three codes that differ.
shown = unit(0x0F, [(3, 2), (1, 3), (1, 2), (0, 3), (31, 5), (0, 1), (87, 12), (71, 12),
                    (0, 1), (0, 1), (0, 1), (0, 1), (1, 1), (0, 1), (1, 1), (319, 14),
                    (239, 14), (1, 1), (1, 4), (1, 1), (0, 1), (2, 8), (1, 4), (1, 1),
                    (5, 8), (4, 8), (6, 8), (0, 1)])
open("vc1-display.vc1", "wb").write(shown + entry + i_frame + p_frame * 4)

# The Main profile at 176x144 without B-frames, 25 frames a second: the sequence layer, then
# each frame's KEY flag and size, time in ms and data (FRMCNT, then PTYPE: 0 I, 1 P).
struct_c = pack([(4, 4), (0, 3), (31, 5), (1, 1), (0, 1), (0, 1), (1, 1), (1, 1), (0, 1),
                 (0, 2), (1, 1), (0, 1), (0, 1), (0, 1), (0, 1), (0, 3), (0, 2), (0, 1), (1, 1)])
frames = 10
rcv = struct.pack("<I", 0xC5000000 | frames) + struct.pack("<I", 4) + struct_c
rcv += struct.pack("<III", 144, 176, 12)
rcv += struct.pack("<III", (2 << 29) | 1000, 2_000_000, 25)
for n in range(frames):
    key = n % 5 == 0
    data = pack([(n % 4, 2), (0 if key else 1, 1), (0x5A5A5A, 24)])
    rcv += struct.pack("<II", (0x80000000 if key else 0) | len(data), n * 40) + data
open("vc1-main.rcv", "wb").write(rcv)
PY
# shellcheck disable=SC2086
ffmpeg $quiet -f vc1 -framerate 25 -i vc1-advanced.vc1 -c copy vc1-advanced.ts
# shellcheck disable=SC2086
ffmpeg $quiet -f vc1 -framerate 25 -i vc1-advanced.vc1 -c copy -mpegts_m2ts_mode 1 \
  vc1-advanced.m2ts
# shellcheck disable=SC2086
ffmpeg $quiet -f vc1 -framerate 25 -i vc1-advanced.vc1 -c copy vc1-advanced.mkv
# shellcheck disable=SC2086
ffmpeg $quiet -f vc1test -i vc1-main.rcv -c copy vc1-main.mkv
# shellcheck disable=SC2086
ffmpeg $quiet -f vc1 -framerate 25 -i vc1-display.vc1 -c copy vc1-display.ts
# AC-3 at 44.1 kHz and 56 kbit/s, mono: from its second frame on, each frame's fifth byte is
# 0x47, what Blu-ray's transport streams have there.
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "sine=frequency=440:duration=0.1:sample_rate=44100" -ac 1 -c:a ac3 \
  -b:a 56k ac3-44k-56.ac3

# An audiobook's tags in each container `pieria probe` reads tags from, a tenth of a second of a
# tone each, and what ffprobe reads of them: the file's tags, and an Ogg file's first stream's,
# one `NAME=value` a line after the file's name.
set -- -metadata "title=Book Title" -metadata "album=Book Album" \
  -metadata "artist=Book Author" -metadata "album_artist=Book Artist" \
  -metadata "composer=Book Composer" -metadata "narrator=Book Narrator" \
  -metadata "genre=Audiobook" -metadata "date=2025" -metadata "comment=Chapter one" \
  -metadata "description=About the book" -metadata "track=1/9" -metadata "disc=1/1" \
  -metadata "publisher=A Publisher" -metadata "copyright=2025 Someone" \
  -metadata "grouping=Series" -metadata "show=A Show" -metadata "network=A Network" \
  -metadata "media_type=2" -metadata "season_number=1" -metadata "episode_sort=3"
book='sine=f=440:d=0.1:r=8000'
for target in flac:flac mp3:libmp3lame m4a:aac opus:libopus mka:flac webm:libopus; do
  # shellcheck disable=SC2086
  ffmpeg $quiet -f lavfi -i "$book" -c:a "${target#*:}" "$@" "book.${target%:*}"
done
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$book" -ac 2 -c:a vorbis -strict -2 "$@" book.ogg

# Matroska tags as other muxers write them: the segment's title, then tags at several target
# levels, a name given twice, names ffmpeg renames, tags nested and in a language, and a track's
# tag, which isn't the file's. ffmpeg's own tags are dropped, and with them the seek head and
# cues, which would point past the inserted tags.
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$book" -c:a flac -map_metadata -1 -metadata "title=Segment Title" \
  book-plain.mka
python3 - <<'PY'
def vint(data, at):
    n = 1
    while not data[at] & (0x80 >> (n - 1)):
        n += 1
    return int.from_bytes(data[at:at + n], "big") & ((1 << (7 * n)) - 1), n

def element_id(data, at):
    n = 1
    while not data[at] & (0x80 >> (n - 1)):
        n += 1
    return int.from_bytes(data[at:at + n], "big"), n

def element(eid, body):
    head = eid.to_bytes((eid.bit_length() + 7) // 8, "big")
    return head + (0x0100000000000000 | len(body)).to_bytes(8, "big") + body

def simple(name, value, language="und", children=()):
    body = element(0x45A3, name.encode()) + element(0x447A, language.encode())
    body += element(0x4487, value.encode())
    return element(0x67C8, body + b"".join(children))

def tag(level, simples, track=None):
    targets = element(0x68CA, bytes([level]))
    if track is not None:
        targets += element(0x63C5, track.to_bytes(4, "big"))
    return element(0x7373, element(0x63C0, targets) + b"".join(simples))

tags = element(0x1254C367, b"".join([
    tag(50, [simple("ARTIST", "First Author"), simple("TITLE", "Album Title"),
             simple("ARTIST", "Book Author"), simple("NARRATOR", "Book Narrator"),
             simple("SUMMARY", "Résumé", "fre"),
             simple("ALBUM", "Book Album", children=[simple("SORT_WITH", "Album, Book")])]),
    tag(30, [simple("PART_NUMBER", "4"), simple("LEAD_PERFORMER", "A Reader"),
             simple("ENCODER", "Some muxer")]),
    tag(30, [simple("LANGUAGE", "eng")], track=1),
]))
data = open("book-plain.mka", "rb").read()
_, n = element_id(data, 0)
size, m = vint(data, n)
at = n + m + size
head = data[:at]
_, n = element_id(data, at)
_, m = vint(data, at + n)
at += n + m
body, placed = b"", False
while at < len(data):
    eid, n = element_id(data, at)
    size, m = vint(data, at + n)
    raw = data[at:at + n + m + size]
    at += n + m + size
    # Seek head, cues, void and tags out.
    if eid in (0x114D9B74, 0x1C53BB6B, 0xEC, 0x1254C367):
        continue
    if eid == 0x1F43B675 and not placed:
        body, placed = body + tags, True
    body += raw
open("book-tags.mka", "wb").write(head + element(0x18538067, body))
PY
rm book-plain.mka

for name in book.flac book.mp3 book.m4a book.opus book.ogg book.mka book.webm book-tags.mka; do
  echo "$name"
  case $name in
    *.opus | *.ogg) entries=stream_tags ;;
    *) entries=format_tags ;;
  esac
  # Not `-of flat`, which writes `-` and `/` in names as `_`.
  ffprobe -v error -show_entries "$entries" -of default=noprint_wrappers=1 "$name" |
    sed -E -n 's/^TAG:([^=]*)=(.*)$/\1=\2/p'
done > book-ffprobe.txt
# Cover art and fonts: a 16x16 JPEG and PNG made by ffmpeg, and a stand-in font (a few bytes
# named as one), attached to Matroska audio; the JPEG as the front cover of FLAC, MP3 (ID3v2.4
# and ID3v2.3) and M4A files. Then what ffprobe lists of each file's streams, one
# `index,codec_type,attached_pic,mimetype,filename,size` a line after the file's name, the size
# an attachment's data or a cover's one packet.
art=$(mktemp -d)
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i color=c=red:s=16x16 -frames:v 1 "$art/cover.jpg"
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i color=c=blue:s=16x16 -frames:v 1 "$art/back.png"
printf 'not a real font' > "$art/font.ttf"
tone1='sine=f=440:d=0.5:r=8000'
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$tone1" -c:a flac \
  -attach "$art/cover.jpg" -metadata:s:t:0 mimetype=image/jpeg \
  -attach "$art/font.ttf" -metadata:s:t:1 mimetype=font/ttf \
  -attach "$art/back.png" -metadata:s:t:2 mimetype=image/png cover.mka
for target in flac:flac:flac mp3:libmp3lame:mp3 m4a:aac:ipod; do
  ext=${target%%:*} rest=${target#*:}
  # shellcheck disable=SC2086
  ffmpeg $quiet -f lavfi -i "$tone1" -i "$art/cover.jpg" -map 0 -map 1 -c:a "${rest%:*}" \
    -c:v copy -disposition:v attached_pic -metadata:s:v title=Front -f "${rest#*:}" \
    "cover.$ext"
done
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$tone1" -i "$art/back.png" -map 0 -map 1 -c:a libmp3lame -c:v copy \
  -disposition:v attached_pic -id3v2_version 3 cover-v23.mp3
rm -r "$art"
for name in cover.mka cover.flac cover.mp3 cover-v23.mp3 cover.m4a; do
  echo "$name"
  sizes=$(ffprobe -v error -show_entries packet=stream_index,size -of csv=p=0 "$name" |
    awk -F, '!seen[$1]++ { print $1 "=" $2 }')
  ffprobe -v error -show_entries \
    stream=index,codec_type,extradata_size:stream_disposition=attached_pic:stream_tags=mimetype,filename \
    -of json "$name" | python3 -c '
import json, sys
sizes = dict(line.split("=") for line in sys.argv[1].split())
for s in json.load(sys.stdin)["streams"]:
    tags = s.get("tags", {})
    size = s.get("extradata_size") if s["codec_type"] == "attachment" else sizes.get(str(s["index"]))
    print(",".join(str(v) for v in (s["index"], s["codec_type"], s["disposition"]["attached_pic"],
                                    tags.get("mimetype", ""), tags.get("filename", ""), size)))
' "$sizes"
done > cover-ffprobe.txt
# H.264 with two B-frames between references and a keyframe every half second, six seconds of
# 64x48 at 24 frames a second, with AAC beside it, in each container `pieria packets` reads:
# Matroska with cues and without (written to a pipe, where ffmpeg writes none), MP4, MPEG-TS and
# AVI; then ffprobe's video packets for the stretches the packet tests read, one block a file,
# each line `pts,dts,flags`.
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i testsrc2=s=64x48:r=24:d=6 -f lavfi -i "sine=f=440:d=6:r=8000" \
  -c:v libx264 -preset veryfast -crf 45 -g 12 -keyint_min 12 -sc_threshold 0 -bf 2 \
  -pix_fmt yuv420p -c:a aac -b:a 16k packets.mkv
for out in packets.mp4 packets.ts; do
  # shellcheck disable=SC2086
  ffmpeg $quiet -i packets.mkv -c copy "$out"
done
# shellcheck disable=SC2086
ffmpeg $quiet -i packets.mkv -c copy -f matroska - > packets-uncued.mkv
# AVI encoded apart, at 24 frames a second: a copy would keep Matroska's millisecond clock and
# fill each gap between frames with empty chunks.
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i testsrc2=s=64x48:r=24:d=6 -c:v libx264 -preset veryfast -crf 45 \
  -g 12 -keyint_min 12 -sc_threshold 0 -bf 2 -pix_fmt yuv420p packets.avi
# ffprobe lands a transport stream's seeks on frames near the time asked, not on keyframes, so
# that file's reference is its whole list, from which the tests pick the keyframe before each
# start.
intervals='%+#5,1.95%+#1,2.3%+#1,0%+#1,9%+#1,-5%+#1,1.2%1.5,2.5%+0.3,5.4%'
for name in packets.mkv packets-uncued.mkv packets.mp4 packets.avi packets.ts; do
  echo "$name"
  case $name in
    *.ts) set -- ;;
    *) set -- -read_intervals "$intervals" ;;
  esac
  ffprobe -v error -select_streams v:0 "$@" -show_entries packet=pts_time,dts_time,flags \
    -of csv=p=0 "$name" | sed 's/,$//'
done > packets-ffprobe.txt
# Ogg files that don't start at 0, as ffmpeg copies them with their times moved: Opus, Vorbis
# and FLAC copied with two seconds' offset; then each one's start as ffprobe gives it, and an
# unmoved Opus file's.
for target in opus:libopus ogg:vorbis oga:flac; do
  # shellcheck disable=SC2086
  ffmpeg $quiet -f lavfi -i "sine=d=1.5:r=48000" -ac 2 -b:a 24k -c:a "${target#*:}" -strict -2 \
    "start.${target%:*}"
  # shellcheck disable=SC2086
  ffmpeg $quiet -i "start.${target%:*}" -c copy -output_ts_offset 2 "start-offset.${target%:*}"
done
rm start.ogg start.oga
# Vorbis of long and short blocks moved the same way, on more than one page.
# shellcheck disable=SC2086
ffmpeg $quiet -i ../../../pieria-vorbis/tests/files/stereo-clicks.ogg -c copy -output_ts_offset 2 \
  -page_duration 100000 start-blocks.ogg
for name in start.opus start-offset.opus start-offset.ogg start-offset.oga start-blocks.ogg; do
  echo "$name,$(ffprobe -v error -show_entries format=start_time -of csv=p=0 "$name")"
done > start-ffprobe.txt
# Parameter sets in the stream only: H.264 with its sequence and picture parameter sets before
# every keyframe, and AV1 with its sequence header in every key frame, each in an MP4 file whose
# configuration record is then emptied by hand (H.264's `avcC` of no parameter sets, AV1's
# `av1C` of no configuration OBUs), as some writers leave them. Then what ffprobe gives of each
# video stream: `width,height,extradata_size`.
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i testsrc2=s=96x64:r=10:d=1 -c:v libx264 -preset veryfast -crf 45 -g 5 \
  -x264-params repeat-headers=1 -bsf:v h264_metadata -f h264 - |
  ffmpeg $quiet -f h264 -framerate 10 -i - -c copy h264-in-stream.mp4
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i testsrc2=s=96x64:r=10:d=1 -c:v libsvtav1 -preset 12 -crf 60 -g 5 \
  -pix_fmt yuv420p av1-in-stream.mp4
python3 - <<'PY'
import struct

def resize(data, path, at, end, delta):
    """Grows or shrinks every atom on `path`, the atoms holding the one being changed."""
    while at < end:
        size = int.from_bytes(data[at:at + 4], "big")
        kind = bytes(data[at + 4:at + 8])
        if kind == path[0]:
            struct.pack_into(">I", data, at, size + delta)
            if len(path) > 1:
                skip = {b"stsd": 16, b"avc1": 86, b"av01": 86}.get(kind, 8)
                resize(data, path[1:], at + skip, at + size, delta)
            return
        at += size

for name, entry, record, keep in [("h264-in-stream.mp4", b"avc1", b"avcC", 5),
                                  ("av1-in-stream.mp4", b"av01", b"av1C", 4)]:
    data = bytearray(open(name, "rb").read())
    at = data.find(record) - 4
    size = int.from_bytes(data[at:at + 4], "big")
    body = data[at + 8:at + size]
    # H.264: the record's first five bytes, then no SPS (0xE0) and no PPS; AV1: its four.
    new = bytes(body[:keep]) + (b"\xe0\x00" if record == b"avcC" else b"")
    delta = len(new) - len(body)
    path = [b"moov", b"trak", b"mdia", b"minf", b"stbl", b"stsd", entry, record]
    moov = data.find(b"moov") - 4
    assert moov > data.find(b"mdat"), "the movie atom must follow the media"
    resize(data, path, 0, len(data), delta)
    data[at + 8:at + size] = new
    open(name, "wb").write(data)
PY
for name in h264-in-stream.mp4 av1-in-stream.mp4; do
  echo "$name"
  ffprobe -v error -select_streams v:0 -show_entries stream=width,height,extradata_size \
    -of csv=p=0 "$name"
done > in-stream-ffprobe.txt
# Two more: AV1 whose `av1C` holds a padding OBU where its sequence header was, and H.264 in
# Matroska whose codec private data is a record of no parameter sets. Then the same of each, in
# their own list.
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i testsrc2=s=96x64:r=10:d=1 -c:v libsvtav1 -preset 12 -crf 60 -g 5 \
  -pix_fmt yuv420p av1-padded-record.mp4
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i testsrc2=s=96x64:r=10:d=1 -c:v libx264 -preset veryfast -crf 45 -g 5 \
  -x264-params repeat-headers=1 h264-in-stream.mkv
python3 - <<'PY'
import struct

def resize(data, path, at, end, delta):
    """Grows or shrinks every atom on `path`, the atoms holding the one being changed."""
    while at < end:
        size = int.from_bytes(data[at:at + 4], "big")
        kind = bytes(data[at + 4:at + 8])
        if kind == path[0]:
            struct.pack_into(">I", data, at, size + delta)
            if len(path) > 1:
                skip = {b"stsd": 16, b"avc1": 86, b"av01": 86}.get(kind, 8)
                resize(data, path[1:], at + skip, at + size, delta)
            return
        at += size

# AV1: the record's four bytes, then a padding OBU (type 15, with a size field, of no bytes)
# where its sequence header was.
data = bytearray(open("av1-padded-record.mp4", "rb").read())
at = data.find(b"av1C") - 4
size = int.from_bytes(data[at:at + 4], "big")
body = data[at + 8:at + size]
new = bytes(body[:4]) + b"\x7a\x00"
path = [b"moov", b"trak", b"mdia", b"minf", b"stbl", b"stsd", b"av01", b"av1C"]
assert data.find(b"moov") > data.find(b"mdat"), "the movie atom must follow the media"
resize(data, path, 0, len(data), len(new) - len(body))
data[at + 8:at + size] = new
open("av1-padded-record.mp4", "wb").write(data)

# H.264 in Matroska: the track's codec private data cut to a record of no parameter sets, the
# bytes it leaves filled with a Void element, so no size around it changes.
data = bytearray(open("h264-in-stream.mkv", "rb").read())
at = data.find(b"\x63\xa2", data.find(b"V_MPEG4/ISO/AVC"))
first = data[at + 2]
n = 1
while not first & (0x80 >> (n - 1)):
    n += 1
size = int.from_bytes(data[at + 2:at + 2 + n], "big") & ((1 << (7 * n)) - 1)
whole = 2 + n + size
record = bytes(data[at + 2 + n:at + 2 + n + 5]) + b"\xe0\x00"
private = b"\x63\xa2" + bytes([0x80 | len(record)]) + record
gap = whole - len(private)
assert gap >= 9
void = b"\xec" + (0x0100000000000000 | (gap - 9)).to_bytes(8, "big") + b"\0" * (gap - 9)
data[at:at + whole] = private + void
open("h264-in-stream.mkv", "wb").write(data)
PY
for name in av1-padded-record.mp4 h264-in-stream.mkv; do
  echo "$name"
  ffprobe -v error -select_streams v:0 -show_entries stream=width,height,extradata_size \
    -of csv=p=0 "$name"
done > in-stream-records-ffprobe.txt
# Track names, languages and roles: an MP4 file of video, two AAC tracks (one commentary) and a
# timed text track (forced, for the hard of hearing), each named, as ffmpeg's MP4 writer writes
# names (`udta`'s `name`) and roles (`kind`); an Ogg file of two Opus streams with their own
# LANGUAGE and TITLE comments; and Matroska subtitles named, one default. Then what ffprobe lists
# of each stream, one `index,type,language,title,default,forced,comment,hearing_impaired,
# visual_impaired` a line after the file's name.
labels=$(mktemp -d)
printf '1\n00:00:00,000 --> 00:00:00,500\nHello\n' > "$labels/lines.srt"
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i testsrc2=s=64x48:r=10:d=1 -f lavfi -i "sine=d=1:r=8000" \
  -f lavfi -i "sine=f=220:d=1:r=8000" -i "$labels/lines.srt" -map 0 -map 1 -map 2 -map 3 \
  -c:v libx264 -preset veryfast -crf 45 -c:a aac -b:a 16k -c:s mov_text \
  -metadata:s:a:0 "title=Main audio" -metadata:s:a:0 language=eng \
  -metadata:s:a:1 "title=Director commentary" -disposition:a:1 comment \
  -metadata:s:s:0 "title=English SDH" -metadata:s:s:0 language=fra \
  -disposition:s:0 forced+hearing_impaired labels.mp4
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "sine=d=0.5:r=8000" -f lavfi -i "sine=f=220:d=0.5:r=8000" -map 0 \
  -map 1 -c:a libopus -metadata:s:a:0 language=fra -metadata:s:a:0 "title=Français" \
  -metadata:s:a:1 language=deu -metadata:s:a:1 "title=Deutsch" labels.opus
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i testsrc2=s=64x48:r=10:d=1 -i "$labels/lines.srt" -i "$labels/lines.srt" \
  -map 0 -map 1 -map 2 -c:v libx264 -preset veryfast -crf 45 -c:s srt \
  -metadata:s:s:0 title=Signs -metadata:s:s:0 language=eng -disposition:s:0 default \
  -metadata:s:s:1 "title=Full subtitles" -metadata:s:s:1 language=jpn -disposition:s:1 0 \
  labels.mkv
# An audio description track: AAC marked for the visually impaired, which ffmpeg's MP4 writer
# writes as the `description` role.
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "sine=d=0.5:r=8000" -c:a aac -b:a 16k \
  -metadata:s:a:0 "title=Audio description" -disposition:a:0 default+visual_impaired \
  labels-described.mp4
rm -r "$labels"
for name in labels.mp4 labels.opus labels.mkv labels-described.mp4; do
  echo "$name"
  ffprobe -v error -show_entries \
    stream=index,codec_type:stream_tags=language,title:stream_disposition=default,forced,comment,hearing_impaired,visual_impaired \
    -of json "$name" | python3 -c '
import json, sys
for s in json.load(sys.stdin)["streams"]:
    t, d = s.get("tags", {}), s["disposition"]
    print(",".join(str(v) for v in (s["index"], s["codec_type"], t.get("language", ""),
        t.get("title", ""), d["default"], d["forced"], d["comment"], d["hearing_impaired"],
        d["visual_impaired"])))
'
done > labels-ffprobe.txt
# Chapters in music files' tags, two seconds of a tone each: ID3v2.4 `CHAP` frames from
# ffmpeg's MP3 writer and ID3v2.3 ones as other taggers write them; `CHAPTERxxx` comments in
# FLAC and Ogg Vorbis (names in either case, one chapter without a title); and Nero's `chpl`
# list, written by hand into M4A files in both versions
# observed. Then what ffprobe reads of their chapters, and of a Matroska file's, one
# `start,end,title` a line after the file's name.
chapters=$(mktemp)
cat > "$chapters" <<'META'
;FFMETADATA1
[CHAPTER]
TIMEBASE=1/1000
START=0
END=800
title=Opening
[CHAPTER]
TIMEBASE=1/1000
START=800
END=1500
title=Second part
[CHAPTER]
TIMEBASE=1/1000
START=1500
END=2000
title=Lëtzte
META
tone2='sine=f=440:d=2:r=8000'
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$tone2" -i "$chapters" -map 0 -map_chapters 1 -c:a libmp3lame \
  chapters.mp3
rm -f "$chapters"
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$tone2" -c:a flac -metadata CHAPTER000=00:00:00.000 \
  -metadata CHAPTER000NAME=Opening -metadata CHAPTER001=00:00:00.800 \
  -metadata "CHAPTER001NAME=Second part" -metadata CHAPTER002=00:00:01.500 \
  -metadata CHAPTER002NAME=Lëtzte chapters.flac
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$tone2" -ac 2 -c:a vorbis -strict -2 \
  -metadata chapter001=00:00:00.000 -metadata chapter001name=Opening \
  -metadata CHAPTER002=00:00:00.800 -metadata CHAPTER010=00:00:01.500 \
  -metadata CHAPTER010NAME=Lëtzte chapters.ogg
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$tone2" -c:a aac chapters-plain.m4a
python3 - <<'PY'
import struct

# ID3v2.3 from the ID3v2.4 tag: the same CHAP frames with plain sizes, the last one's title
# left out.
def syncsafe(n):
    return bytes([(n >> 21) & 0x7F, (n >> 14) & 0x7F, (n >> 7) & 0x7F, n & 0x7F])
def frame(fid, body):
    return fid + struct.pack(">I", len(body)) + b"\0\0" + body
def chap(eid, start, end, title):
    sub = frame(b"TIT2", b"\1\xff\xfe" + title.encode("utf-16-le") + b"\0\0") if title else b""
    return frame(b"CHAP", eid + b"\0" + struct.pack(">IIII", start, end, 0xFFFFFFFF,
                                                    0xFFFFFFFF) + sub)
frames = frame(b"TIT2", b"\0Book") + chap(b"c1", 800, 1500, "Second part") \
    + chap(b"c0", 0, 800, "Opening") + chap(b"c2", 1500, 2000, None)
mp3 = open("chapters.mp3", "rb").read()
skip = 10 + sum((b & 0x7F) << s for b, s in zip(mp3[6:10], (21, 14, 7, 0)))
open("chapters-v23.mp3", "wb").write(b"ID3\3\0\0" + syncsafe(len(frames)) + frames + mp3[skip:])

# Nero's chapter list in the movie's user data, which ffmpeg's M4A writer puts after the media.
def find(data, at, end, kind):
    while at < end:
        size = int.from_bytes(data[at:at + 4], "big")
        if data[at + 4:at + 8] == kind:
            return at, size
        at += size
plain = open("chapters-plain.m4a", "rb").read()
for version in (0, 1):
    d = bytearray(plain)
    moov, moov_size = find(d, 0, len(d), b"moov")
    udta, udta_size = find(d, moov + 8, moov + moov_size, b"udta")
    entries = [(0, "Opening"), (8_000_000, "Second part"), (15_000_000, "Lëtzte")]
    body = bytes([version, 0, 0, 0]) + (b"\0" * 4 if version == 1 else b"") + bytes([3])
    for start, name in entries:
        body += struct.pack(">QB", start, len(name.encode())) + name.encode()
    atom = struct.pack(">I", 8 + len(body)) + b"chpl" + body
    d[udta + udta_size:udta + udta_size] = atom
    struct.pack_into(">I", d, udta, udta_size + len(atom))
    struct.pack_into(">I", d, moov, moov_size + len(atom))
    open("chapters-nero%d.m4a" % version, "wb").write(d)
PY
rm chapters-plain.m4a
# FLAC comment chapters as a tagger might leave them: numbers out of time order, and one number's
# start and name each given twice, written by hand in place of ffmpeg's comment block.
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$tone2" -c:a flac chapters-plain.flac
python3 - <<'PY'
import struct

fields = ["CHAPTER000=00:00:00.000", "CHAPTER000NAME=Opening", "CHAPTER002=00:00:00.500",
          "CHAPTER002NAME=Earlier", "CHAPTER001=00:00:00.800", "CHAPTER001=00:00:01.200",
          "CHAPTER001NAME=First", "CHAPTER001NAME=Later"]
comments = struct.pack("<I", 4) + b"test" + struct.pack("<I", len(fields))
for field in fields:
    comments += struct.pack("<I", len(field.encode())) + field.encode()
d = open("chapters-plain.flac", "rb").read()
at, blocks = 4, []
while True:
    head, size = d[at], int.from_bytes(d[at + 1:at + 4], "big")
    blocks.append((head & 0x7F, d[at + 4:at + 4 + size]))
    at += 4 + size
    if head & 0x80:
        break
out = b"fLaC"
for i, (kind, body) in enumerate(blocks):
    body = comments if kind == 4 else body
    out += bytes([kind | (0x80 if i == len(blocks) - 1 else 0)]) + len(body).to_bytes(3, "big")
    out += body
open("chapters-twice.flac", "wb").write(out + d[at:])
PY
rm chapters-plain.flac
for name in chapters.mp3 chapters-v23.mp3 chapters.flac chapters.ogg chapters-nero0.m4a \
  chapters-nero1.m4a ../../../pieria-mkv/tests/files/h264-aac-srt.mkv chapters-twice.flac; do
  echo "${name##*/}"
  ffprobe -v error -show_entries chapter=start_time,end_time:chapter_tags=title \
    -of csv=p=0 "$name"
done > chapters-ffprobe.txt

# Frame rates: video whose timing makes ffprobe's average and base rates part, a second of
# 96x64 each. MP4 at 24 fps for half a second, then 12; H.264, HEVC and MPEG-2 in transport
# streams presented at another rate than their own timing says (every frame twice as long,
# interlaced frames a field apart, film's 3:2 pulldown), and HEVC without timing; Matroska with
# a frame duration rounded to the microsecond, and with none.
small='testsrc2=s=96x64:d=1'
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$small:r=24" -vf "select='lt(t\,0.5)+not(mod(n\,2))'" -fps_mode vfr \
  -c:v libx264 -preset ultrafast -crf 45 rates-vfr.mp4
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$small:r=25" -c:v libx264 -preset ultrafast -crf 45 \
  -bsf:v 'setts=pts=PTS*2:dts=DTS*2' rates-slow.ts
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$small:r=25" -c:v libx265 -preset ultrafast -crf 45 \
  -x265-params log-level=error -bsf:v 'setts=pts=PTS*2:dts=DTS*2' rates-slow-hevc.ts
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$small:r=25" -c:v libx265 -preset ultrafast -crf 45 \
  -x265-params vui-timing-info=0:hrd=0:log-level=error -bsf:v 'setts=pts=PTS*2:dts=DTS*2' \
  rates-untimed-hevc.ts
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$small:r=25" -vf setfield=tff -c:v libx264 -preset ultrafast -crf 45 \
  -flags +ildct+ilme -x264-params tff=1 -f h264 rates-fields.h264
# shellcheck disable=SC2086
ffmpeg $quiet -r 50 -f h264 -i rates-fields.h264 -c copy rates-fields.ts
rm rates-fields.h264
# Pulldown as a transport stream times it: frames alternately three fields and two long, in
# 90 kHz ticks.
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$small:r=24000/1001" -c:v mpeg2video -q:v 31 -bf 0 rates-film.ts
# shellcheck disable=SC2086
ffmpeg $quiet -i rates-film.ts -c copy -bsf:v 'setts=ts=trunc(N/2)*7507+mod(N\,2)*4504' \
  rates-pulldown.ts
rm rates-film.ts
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$small:r=24000/1001" -c:v libx264 -preset ultrafast -crf 45 rates-plain.mkv
python3 - <<'PY'
# Matroska's DefaultDuration (ID 0x23E383): 41,708,000 ns in one file, an EBML Void element of
# the same length in the other.
d = open("rates-plain.mkv", "rb").read()
at = d.find(b"\x23\xe3\x83")
size = d[at + 3] & 0x7F
end = at + 4 + size
open("rates-rounded.mkv", "wb").write(d[:at + 4] + (41708000).to_bytes(size, "big") + d[end:])
void = bytes([0xEC, 0x80 | (end - at - 2)]) + bytes(end - at - 2)
open("rates-unset.mkv", "wb").write(d[:at] + void + d[end:])
PY
rm rates-plain.mkv
# x264 in a transport stream at 24 frames a second, its timing not said to be fixed as x264
# writes it: once variable-rate on a 1/1000 s clock, one frame 20 ms late (ffprobe 24/1), and
# once constant (ffprobe 24/1).
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$small:r=24,setpts='N/24/TB+if(gt(N,10),0.02,0)/TB'" \
  -c:v libx264 -preset ultrafast -crf 45 -enc_time_base 1/1000 -fps_mode vfr rates-vfr-clock.ts
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$small:r=24" -c:v libx264 -preset ultrafast -crf 45 rates-cfr-clock.ts
# What ffprobe gives for each, and for committed files whose rates part: the file, then its
# first video stream's avg_frame_rate and r_frame_rate.
for name in rates-vfr.mp4 rates-slow.ts rates-slow-hevc.ts rates-untimed-hevc.ts \
  rates-fields.ts rates-pulldown.ts rates-rounded.mkv rates-unset.mkv \
  ../../../pieria-cli/tests/files/stills/h264-cut-96x64.mp4 \
  ../../../pieria-remux/tests/files/h264-languages.mp4 \
  ../../../pieria-fmp4/tests/files/h264-aac.mp4 \
  ../../../pieria-mp4/tests/files/av1-opus-fragmented.mp4 \
  ../../../pieria-cli/tests/files/stills/hevc-layers-96x64.mkv \
  ../../../pieria-avi/tests/files/h264-aac.avi \
  ../../../pieria-mkv/tests/files/linked.mkv vc1-advanced.ts; do
  printf '%s ' "${name#../../../}"
  ffprobe -v error -select_streams V:0 -show_entries stream=avg_frame_rate,r_frame_rate \
    -of csv=p=0 "$name" | head -n 1 | awk -F, '{print $2, $1}'
done > rates-ffprobe.txt

# Stream bit rates: an MP4 track whose media header ends before its samples (the header's
# duration cut by hand to 0.75 s of its 1 s), variable-rate MP3 in Matroska, whose first frame
# (LAME's information frame) names a rate the rest don't keep to, and E-AC-3 7.1 in a transport
# stream.
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i testsrc2=s=96x64:r=10:d=1 -c:v libx264 -preset ultrafast -crf 45 \
  bit-rates-full.mp4
python3 - <<'PY'
import struct
d = bytearray(open("bit-rates-full.mp4", "rb").read())
at = d.find(b"mdhd")
assert d[at + 4] == 0, "a version 0 media header"
scale, duration = struct.unpack(">II", d[at + 16:at + 24])
struct.pack_into(">I", d, at + 20, duration * 3 // 4)
open("bit-rates-short-header.mp4", "wb").write(d)
PY
rm bit-rates-full.mp4
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$tone" -c:a libmp3lame -q:a 4 bit-rates-vbr.mka
# E-AC-3 7.1, a dependent substream's frames after each independent one, in a transport stream.
# shellcheck disable=SC2086
ffmpeg $quiet -i ../../../pieria-ac3/tests/files/7.1.mkv -c copy bit-rates-7.1.ts
# 16-bit stereo PCM in QuickTime whose sample size is cut by hand from 4 to 1, as QuickTime's
# own files may give it: ffprobe gives PCM's rate times channels times depth still.
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i sine=f=440:d=0.1:r=48000 -ac 2 -c:a pcm_s16le -f mov bit-rates-pcm.mov
python3 - <<'PY'
import struct
d = bytearray(open("bit-rates-pcm.mov", "rb").read())
at = d.find(b"stsz")
assert struct.unpack(">I", d[at + 8:at + 12])[0] == 4, "a sample size of 4"
struct.pack_into(">I", d, at + 8, 1)
open("bit-rates-pcm-size1.mov", "wb").write(d)
PY
rm bit-rates-pcm.mov
# What ffprobe gives for each stream's bit_rate, a line a file: its path, then each stream's,
# N/A where it gives none, in order (attachments and pictures left out, and a transport stream's
# streams listed again under its program).
for name in bit-rates-short-header.mp4 bit-rates-vbr.mka bit-rates-7.1.ts \
  ../../../pieria-mp4/tests/files/h264-aac-text.mp4 \
  ../../../pieria-audio/tests/files/aac.m4a \
  ../../../pieria-audio/tests/files/ac3.mp4 \
  ../../../pieria-headers/tests/files/eac3-5.1.mp4 \
  ../../../pieria-audio/tests/files/dts.mp4 \
  ../../../pieria-audio/tests/files/xll-core.mp4 \
  ../../../pieria-mp4/tests/files/av1-opus-fragmented.mp4 \
  ../../../pieria-mp4/tests/files/h264-aac-fragmented.mp4 \
  ../../../pieria-remux/tests/files/hevc-aac-mp4.init.mp4 \
  ../../../pieria-mkv/tests/files/h264-aac-srt.mkv \
  ../../../pieria-ac3/tests/files/7.1.mkv \
  ../../../pieria-audio/tests/files/dts.mka \
  ../../../pieria-audio/tests/files/xll-core.mka \
  ../../../pieria-audio/tests/files/mp3.mka \
  ../../../pieria-audio/tests/files/pcm.mka \
  ../../../pieria-pcm/tests/files/bluray-mono.m2ts \
  ../../../pieria-ts/tests/files/h264-aac.ts \
  ../../../pieria-avi/tests/files/h264-aac.avi \
  ../../../pieria-avi/tests/files/mpeg4-ac3.avi \
  ../../../pieria-avi/tests/files/mjpeg-pcm.avi \
  ../../../pieria-audio/tests/files/vorbis.ogg \
  ../../../pieria-ac3/tests/files/crafted-7.1.eac3 \
  ../../../pieria-audio/tests/files/pcm.wav; do
  printf '%s' "${name#../../../}"
  ffprobe -v error -show_entries stream=index,codec_type,bit_rate:stream_disposition=attached_pic \
    -of csv=p=0 "$name" |
    awk -F, '$1 != "" && !seen[$1]++ && $2 != "attachment" && $4 != 1 {printf " %s", $3}
      END {print ""}'
done > bit-rates-ffprobe.txt

# HDR10+: HEVC whose every frame carries made-up HDR10+ metadata, which x265 reads from a JSON
# file in its input format and writes as SEI messages, in Matroska, MP4 and a transport stream.
# The same metadata is then put by hand into AV1 (a metadata OBU after each temporal delimiter)
# and H.264 (an SEI message before each picture's first slice), as their specifications carry
# an ITU-T T.35 message, and the committed VP9 WebM file is copied without its block addition
# mapping. Then how many frames of each ffprobe shows HDR10+ on.
work=$(mktemp -d)
python3 -I - "$work/hdr10plus.json" <<'PY'
import json, sys
scene = lambda i: {
    "BezierCurveData": {"Anchors": [256, 512, 768] + [1023] * 6, "KneePointX": 0, "KneePointY": 0},
    "LuminanceParameters": {"AverageRGB": 1000, "LuminanceDistributions": {
        "DistributionIndex": [1, 5, 10, 25, 50, 75, 90, 95, 99],
        "DistributionValues": [0, 10, 100, 1000, 2000, 3000, 4000, 5000, 9000]},
        "MaxScl": [10000, 10000, 10000]},
    "NumberOfWindows": 1, "TargetedSystemDisplayMaximumLuminance": 400,
    "SceneFrameIndex": i, "SceneId": 0, "SequenceFrameIndex": i}
json.dump({"JSONInfo": {"HDR10plusProfile": "B", "Version": "1.0"},
           "SceneInfo": [scene(i) for i in range(5)],
           "SceneInfoSummary": {"SceneFirstFrameIndex": [0], "SceneFrameNumbers": [5]},
           "ToolInfo": {"Tool": "make.sh", "Version": "1"}}, open(sys.argv[1], "w"))
PY
pq='colorprim=bt2020:transfer=smpte2084:colormatrix=bt2020nc'
for container in mkv mp4 ts; do
  # shellcheck disable=SC2086
  ffmpeg $quiet -f lavfi -i testsrc2=s=96x64:r=10:d=0.5 -c:v libx265 -preset ultrafast -crf 45 \
    -pix_fmt yuv420p10le -x265-params "log-level=error:info=0:$pq:dhdr10-info=$work/hdr10plus.json" \
    "hdr10plus.$container"
done
# shellcheck disable=SC2086
ffmpeg $quiet -i hdr10plus.ts -c copy -f hevc "$work/hdr10plus.hevc"
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i testsrc2=s=96x64:r=10:d=0.5 -c:v libx264 -preset ultrafast -crf 45 \
  -f h264 "$work/plain.h264"
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i testsrc2=s=96x64:r=10:d=0.5 -c:v libsvtav1 -preset 12 -crf 50 \
  -svtav1-params log-level=0 -f obu "$work/plain.obu" 2>/dev/null
python3 -I - "$work" <<'PY'
import sys
work = sys.argv[1]

def unescape(b):
    out, zeros = bytearray(), 0
    for x in b:
        if zeros >= 2 and x == 3:
            zeros = 0
            continue
        zeros = zeros + 1 if x == 0 else 0
        out.append(x)
    return bytes(out)

def escape(b):
    out, zeros = bytearray(), 0
    for x in b:
        if zeros >= 2 and x <= 3:
            out.append(3)
            zeros = 0
        zeros = zeros + 1 if x == 0 else 0
        out.append(x)
    return bytes(out)

def nal_units(d):
    starts, i = [], 0
    while (j := d.find(b"\0\0\1", i)) >= 0:
        starts.append(j + 3)
        i = j + 3
    for k, s in enumerate(starts):
        unit = d[s:starts[k + 1] - 3 if k + 1 < len(starts) else len(d)]
        yield unit.rstrip(b"\0")

def leb128(n):
    out = bytearray()
    while True:
        b, n = n & 0x7F, n >> 7
        out.append(b | (0x80 if n else 0))
        if not n:
            return bytes(out)

# The T.35 message of the first HEVC prefix SEI (NAL unit type 39), payload type 4.
sei = next(unescape(u[2:]) for u in nal_units(open(work + "/hdr10plus.hevc", "rb").read())
           if (u[0] >> 1) & 0x3F == 39)
assert sei[0] == 4 and sei[1] < 255
t35 = sei[2:2 + sei[1]]
assert t35[:6] == bytes.fromhex("b5003c000104")

# H.264: an SEI NAL unit (type 6) before each picture's first slice (first_mb_in_slice 0).
unit = b"\0\0\0\1\x06" + escape(bytes([4, len(t35)]) + t35 + b"\x80")
out = bytearray()
for u in nal_units(open(work + "/plain.h264", "rb").read()):
    if u[0] & 0x1F in (1, 5) and u[1] & 0x80:
        out += unit
    out += b"\0\0\0\1" + u
open(work + "/hdr10plus.h264", "wb").write(out)

# AV1: a metadata OBU (type 5, with its size) of METADATA_TYPE_ITUT_T35 after each temporal
# delimiter (type 2).
body = leb128(4) + t35 + b"\x80"
meta = bytes([5 << 3 | 2]) + leb128(len(body)) + body
d, out, i = open(work + "/plain.obu", "rb").read(), bytearray(), 0
while i < len(d):
    head, j, size, shift = d[i], i + 1 + (1 if d[i] & 4 else 0), 0, 0
    while True:
        b = d[j]
        j += 1
        size |= (b & 0x7F) << shift
        shift += 7
        if not b & 0x80:
            break
    out += d[i:j + size]
    if (head >> 3) & 0xF == 2:
        out += meta
    i = j + size
open(work + "/hdr10plus.obu", "wb").write(out)

# VP9 WebM without its BlockAdditionMapping (ID 0x41E4): an EBML Void element in its place.
w = bytearray(open("../../../pieria-mkv/tests/files/vp9-hdr10plus.webm", "rb").read())
at = w.find(b"\x41\xe4")
size = w[at + 2] & 0x7F
assert w[at + 2] & 0x80, "a one-byte size"
w[at:at + 3 + size] = bytes([0xEC, 0x80 | (size + 1)]) + bytes(size + 1)
open("hdr10plus-unmapped.webm", "wb").write(w)
PY
# shellcheck disable=SC2086
ffmpeg $quiet -fflags +genpts -r 10 -f h264 -i "$work/hdr10plus.h264" -c copy hdr10plus-h264.mkv
# shellcheck disable=SC2086
ffmpeg $quiet -f obu -i "$work/hdr10plus.obu" -c copy hdr10plus-av1.mp4
# The HEVC stream in AVI, after start codes; ffprobe shows HDR10+ on each of its 5 frames.
# shellcheck disable=SC2086
ffmpeg $quiet -i hdr10plus.mkv -map 0:v -c copy -tag:v HEVC -bsf:v hevc_mp4toannexb hdr10plus.avi
rm -r "$work"
for name in hdr10plus.mkv hdr10plus.mp4 hdr10plus.ts hdr10plus-av1.mp4 hdr10plus-h264.mkv \
  hdr10plus-unmapped.webm ../../../pieria-mkv/tests/files/vp9-hdr10plus.webm \
  ../../../pieria-mkv/tests/files/hevc-hdr10.mkv; do
  shown=$(ffprobe -v error -select_streams v:0 -show_frames -of json "$name" |
    grep -c 'SMPTE2094-40' || true)
  frames=$(ffprobe -v error -select_streams v:0 -count_frames \
    -show_entries stream=nb_read_frames -of csv=p=0 "$name" | head -n 1)
  echo "${name#../../../} $shown $frames"
done > hdr10plus-ffprobe.txt

# Matroska tags in languages, as other muxers write them, in place of `book-tags.mka`'s: the
# older language element and the BCP 47 one, alone and together, the default flag written on, off
# and not at all, names ffmpeg renames, and tags nested in such tags. Then the file's tags as
# ffprobe names them, one `NAME=value` a line.
python3 - <<'PY'
def element(eid, body):
    head = eid.to_bytes((eid.bit_length() + 7) // 8, "big")
    return head + (0x0100000000000000 | len(body)).to_bytes(8, "big") + body

def simple(name, value, language=None, bcp47=None, default=None, children=()):
    body = element(0x45A3, name.encode())
    if language is not None:
        body += element(0x447A, language.encode())
    if bcp47 is not None:
        body += element(0x447B, bcp47.encode())
    if default is not None:
        body += element(0x4484, bytes([default]))
    return element(0x67C8, body + element(0x4487, value.encode()) + b"".join(children))

tags = element(0x1254C367, element(0x7373, element(0x63C0, element(0x68CA, b"\x32")) + b"".join([
    # Both languages and the default flag, the fullest a muxer can write.
    simple("TITLE", "Title", "eng", "en", 1),
    simple("SUMMARY", "Summary", "eng", "en", 1),
    simple("SUMMARY", "Résumé", "fre", "fr", 0),
    simple("SUMMARY", "Zusammenfassung", "ger"),
    simple("COMMENT", "Commentaire", "fr-CA"),
    simple("SYNOPSIS", "Synopsis", None, "fr"),
    simple("SUBJECT", "Subject", "und", "fr", 1),
    simple("KEYWORDS", "Keywords", ""),
    simple("part_number", "3", children=[simple("SORT_WITH", "03")]),
    simple("PART_NUMBER", "4", "fre", None, 0),
    simple("LEAD_PERFORMER", "Lectrice", "fre", None, 1),
    simple("ALBUM", "Livre", "fre", None, 1,
           [simple("PART_NUMBER", "5", "fre", None, 1), simple("SORT_WITH", "Livre, Le")]),
])))
data = open("book-tags.mka", "rb").read()
# The segment and the Tags element have 8-byte sizes, as they were written above.
segment, at = data.index(b"\x18\x53\x80\x67") + 4, data.index(b"\x12\x54\xC3\x67")
size = int.from_bytes(data[at + 4:at + 12], "big") & 0x00FFFFFFFFFFFFFF
body = data[segment + 8:at] + tags + data[at + 12 + size:]
sized = (0x0100000000000000 | len(body)).to_bytes(8, "big")
open("tags-languages.mka", "wb").write(data[:segment] + sized + body)
PY
ffprobe -v error -show_entries format_tags -of default=nw=1 tags-languages.mka |
  sed 's/^TAG://' > tags-languages-ffprobe.txt

# Channel layouts: Blu-ray LPCM in every layout ffmpeg's encoder takes, a millisecond of silence
# in one transport stream each; and AAC in layouts no channel configuration gives, for which
# ffmpeg's encoder writes a program configuration, in one MP4 file. Then ffprobe's `index channels
# layout` of each stream of these and of other crates' AAC files with a program configuration, a
# line each after the file's name.
silence() {
  duration=$1
  shift
  for layout in "$@"; do
    printf ' -f lavfi -i aevalsrc=0:d=%s:s=48000:c=%s' "$duration" "$layout"
  done
}
# shellcheck disable=SC2046,SC2086
ffmpeg $quiet $(silence 0.001 mono stereo 3.0 4.0 quad 5.0 5.1 7.0 7.1) -map 0 -map 1 -map 2 \
  -map 3 -map 4 -map 5 -map 6 -map 7 -map 8 -c:a pcm_bluray -sample_fmt s16 \
  -mpegts_m2ts_mode 1 layouts-lpcm.m2ts
# shellcheck disable=SC2046,SC2086
ffmpeg $quiet $(silence 0.02 2.1 quad hexagonal '6.1(back)' '7.1(wide)' octagonal) -map 0 -map 1 \
  -map 2 -map 3 -map 4 -map 5 -c:a aac layouts-aac.mp4
for name in pieria-probe/layouts-lpcm.m2ts pieria-probe/layouts-aac.mp4 \
  pieria-audio/aac-quad.aac pieria-audio/aac-quad.m4a pieria-audio/aac-quad.mka \
  pieria-aac/ff-hexagonal-32k-chirp.aac pieria-aac/ff-7.1wide-16k-sine.aac \
  pieria-aac/program-order.aac pieria-aac/program-change.aac pieria-headers/aac-2.1.mp4; do
  echo "$name"
  # A transport stream's streams are listed again under its program.
  ffprobe -v error -show_entries stream=index,channels,channel_layout -of json \
    "../../../${name%/*}/tests/files/${name#*/}" 2> /dev/null | python3 -c '
import json, sys
for s in json.load(sys.stdin)["streams"]:
    print(s["index"], s["channels"], s.get("channel_layout", ""))
'
done > layouts-ffprobe.txt

# Languages left untold, and Matroska's roles. Matroska: MP3 tracks marked `und` and default, a
# commentary with an empty language (NULs written by hand), one for the visually impaired and one
# without a language element (a Void element written over it), and subtitles for the hard of
# hearing. A transport stream: MP2 marked `und`, with an empty language (NULs written by hand into
# its ISO 639 language descriptor), without the descriptor, and French. Then ffprobe's streams, listed as in
# `labels-ffprobe.txt`.
work=$(mktemp -d)
printf '1\n00:00:00,000 --> 00:00:00,200\nHello\n' > "$work/lines.srt"
tone='-f lavfi -i sine=d=0.2:r=16000'
# shellcheck disable=SC2086
ffmpeg $quiet $tone $tone $tone $tone -i "$work/lines.srt" -map 0 -map 1 -map 2 -map 3 -map 4 \
  -c:a libmp3lame -b:a 8k -c:s srt -metadata:s:0 language=und -metadata:s:1 language=xxa \
  -metadata:s:2 language=fra -metadata:s:3 language=xxb -metadata:s:4 language=eng \
  -disposition:0 default -disposition:1 comment -disposition:2 visual_impaired \
  -disposition:3 0 -disposition:4 hearing_impaired "$work/roles.mkv"
# shellcheck disable=SC2086
ffmpeg $quiet $tone $tone $tone $tone -map 0 -map 1 -map 2 -map 3 -c:a mp2 -b:a 8k \
  -metadata:s:0 language=und -metadata:s:1 language=xxa -metadata:s:3 language=fra "$work/languages.ts"
python3 - "$work" <<'PY'
import sys
work = sys.argv[1]
d = open(work + "/roles.mkv", "rb").read()
language = b"\x22\xB5\x9C"
assert d.count(language + b"\x83xxa") == 1 and d.count(language + b"\x83xxb") == 1
d = d.replace(language + b"\x83xxa", language + b"\x83\0\0\0")
d = d.replace(language + b"\x83xxb", b"\xEC\x85" + bytes(5))
open("labels-roles.mkv", "wb").write(d)

def crc(data):
    c = 0xFFFFFFFF
    for b in data:
        c ^= b << 24
        for _ in range(8):
            c = (c << 1 ^ (0x04C11DB7 if c & 0x80000000 else 0)) & 0xFFFFFFFF
    return c.to_bytes(4, "big")

d = bytearray(open(work + "/languages.ts", "rb").read())
found = 0
for at in range(0, len(d), 188):
    packet = d[at:at + 188]
    if b"\x0A\x04xxa" not in packet:
        continue
    # A program map section, whole in one packet after its pointer byte.
    assert packet[3] & 0x30 == 0x10 and packet[4] == 0 and packet[5] == 2
    end = 8 + ((packet[6] & 0x0F) << 8 | packet[7])
    section = packet[5:end - 4].replace(b"\x0A\x04xxa", b"\x0A\x04\0\0\0")
    d[at + 5:at + end] = section + crc(section)
    found += 1
assert found
open("labels-languages.ts", "wb").write(d)
PY
rm -r "$work"
for name in labels-roles.mkv labels-languages.ts; do
  echo "$name"
  ffprobe -v error -show_entries \
    stream=index,codec_type:stream_tags=language,title:stream_disposition=default,forced,comment,hearing_impaired,visual_impaired \
    -of json "$name" | python3 -c '
import json, sys
for s in json.load(sys.stdin)["streams"]:
    t, d = s.get("tags", {}), s["disposition"]
    print(",".join(str(v) for v in (s["index"], s["codec_type"], t.get("language", ""),
        t.get("title", ""), d["default"], d["forced"], d["comment"], d["hearing_impaired"],
        d["visual_impaired"])))
'
done > labels-untold-ffprobe.txt

# MPEG-1 video in the containers ffmpeg puts it in, its pixels asked for as 12:11.
for kind in avi mkv mov mp4 ts; do
  ffmpeg -hide_banner -loglevel error -y -f lavfi -i testsrc2=size=64x48:rate=30000/1001 \
    -frames:v 4 -c:v mpeg1video -bf 2 -aspect 16:11 -q:v 12 -fflags +bitexact \
    -flags:v +bitexact "mpeg1.$kind"
done

# A transport stream whose sound ends 0.8 s after its video.
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i testsrc2=size=64x48:rate=25:duration=0.4 \
  -f lavfi -i sine=f=440:d=1.2:r=48000 -c:v libx264 -preset ultrafast -crf 40 -c:a aac -b:a 32k \
  -bitexact sound-past-video.ts
# Film coded as a sequence that may hold fields, which says nothing of it (MP4), and in its picture
# timing messages that its frames are whole (MPEG-TS).
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i testsrc2=s=64x48:r=25:d=0.2 -c:v libx264 -preset ultrafast -crf 45 \
  -x264-params fake-interlaced=1 film-in-fields.mp4
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i testsrc2=s=64x48:r=25:d=0.2 -c:v libx264 -preset ultrafast -crf 45 \
  -x264-params fake-interlaced=1:pic-struct=1 film-in-fields.ts
# Everything ffmpeg can say of an AVI file, and what ffprobe reads back.
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i testsrc2=s=64x48:r=25:d=0.12 -c:v mpeg4 -q:v 31 -metadata title="The Tést" \
  -metadata artist="A Player" -metadata album="The Album" -metadata comment="A comment" \
  -metadata copyright="No one" -metadata date=2001 -metadata genre=Drama -metadata language=eng \
  -metadata track=3 tags.avi
ffprobe -v error -show_entries format_tags -of flat=s=. tags.avi | sed 's/^format\.tags\.//;s/"//g' \
  > tags-avi-ffprobe.txt


# Pictures to be shown turned: ffmpeg's display matrix in MP4's and QuickTime's track headers, and
# as Matroska's projection. `-display_rotation` counts counterclockwise; `-display_hflip` flips the
# picture left to right as well.
work=$(mktemp -d)
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i testsrc2=size=64x48:rate=25 -frames:v 1 -c:v libx264 -preset ultrafast \
  -crf 40 -bsf:v filter_units=remove_types=6 "$work/plain.mp4"
turned() {
  name=$1
  shift
  # shellcheck disable=SC2086
  ffmpeg $quiet "$@" -i "$work/plain.mp4" -c copy "turned-$name"
}
for kind in mp4 mkv; do
  turned "0.$kind"
  for angle in 90 180 270 45; do
    turned "$angle.$kind" -display_rotation $angle
  done
  for angle in 0 90 180 270; do
    turned "mirrored$angle.$kind" -display_rotation $angle -display_hflip
  done
done
turned 90.mov -display_rotation 90
turned mirrored90.mov -display_rotation 90 -display_hflip
rm -r "$work"
# The movie header's matrix applies too: the same turn in both adds up to half a turn.
python3 - <<'PY'
import struct
quarter = struct.pack(">9i", 0, -65536, 0, 65536, 0, 0, 0, 0, 0x40000000)
for name, out in (("turned-0.mp4", "turned-movie90.mp4"), ("turned-90.mp4", "turned-movie-and-90.mp4")):
    d = bytearray(open(name, "rb").read())
    at = d.index(b"mvhd") + 4 + 4 + 16 + 16
    d[at:at + 36] = quarter
    open(out, "wb").write(d)
PY
# Each one's rotation, and whether its matrix mirrors: a determinant below 0.
for name in turned-*.m??; do
  ffprobe -v error -show_streams -of json "$name" | python3 -c '
import json, sys
matrix = [d for s in json.load(sys.stdin)["streams"] for d in s.get("side_data_list", []) if "rotation" in d]
if not matrix:
    print(sys.argv[1], "none")
for m in matrix:
    a, b, _, c, d = [int(v) for v in m["displaymatrix"].replace("\n", " ").split() if ":" not in v][:5]
    print(sys.argv[1], m["rotation"], "mirrored" if a * d < b * c else "turned")
' "$name"
done > turned-ffprobe.txt
