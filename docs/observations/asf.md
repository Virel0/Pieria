# ASF, as ffmpeg writes it and ffprobe reads it

The specification of ASF isn't free to use, so `pieria-asf` was written from what follows alone: files
ffmpeg made, compared byte by byte as one thing at a time was changed, and ffprobe's answers about
them and about copies with bytes changed by hand or laid out again by a script. Both programs were run
as black boxes. No specification, transcription of one or other program's code was read.

Four words stand for things described below. The header is the first object, which describes the file. A data
packet is one of the pieces, usually all of one size, that the sound and pictures are cut into. A payload is
what a data packet holds of one frame: the frame, or a part of it. The preroll is the number of
milliseconds every time in the file is ahead by.

"Not read" below means ffprobe answered the same whatever the bytes held, and Pieria leaves them
alone too. "Rewritten" marks what ffmpeg never wrote: it was put into a copy of one of its files, and is
taken as shown where ffprobe then gave the same streams and the same packets, by their time, size and data.

## Files observed

ffmpeg 9.0 encodes of its own test pictures and tones, about 90 files: WMV 1 and 2, MS-MPEG-4 v3,
Motion JPEG, H.264, MPEG-4 Part 2, MPEG-1 and MPEG-2 video, H.263+ and FLV's; Windows Media Audio 1 and 2,
MP3, MP2, AAC, AC-3, E-AC-3, DTS, FLAC, PCM and ADPCM; with and without B-frames; from 5 to 60 frames
a second and up to 30 seconds; data packets of 100 to 65,536 bytes; up to three streams; languages, tags
and chapters; files written to a pipe; VC-1 and H.264 copied from Matroska and MP4. Then 60 more with
everything chosen at random, to check the result. `crates/pieria-asf/tests/files/make.sh` makes the
small ones the tests read.

ffmpeg refused to write HEVC, Opus, Vorbis, TrueHD, ALAC and WavPack.

The rewritten files were made from the frames of the small ones. `crates/pieria-asf/tests/files/rewrite.py`
makes five of them for the tests. 600 more had their packets' fields, widths and sizes chosen at random, and
Pieria listed the same frames as ffprobe in all 600.

## Objects

Every number is little-endian. A file is a run of objects: a 16-byte identifier, a 64-bit size that
counts these 24 bytes, and the content. The first object is the header, the second holds the data
packets, and files with video end with an index.

Rewritten: ffprobe passes over an object of an identifier it doesn't know by its size. Made-up ones of 0, 1, 40 and
5,000 bytes were put into four files, in 212 places and sizes: before and after every object in the header, in the
object there that holds others, before the data, between the data and the index, and at the end. No answer
changed but the file's size and bit rate. A seek still used the index after one.

After its 24 bytes the header has the number of objects in it (32 bits) and the bytes `01 02`, all
three not read, then those objects:

| Identifier | What it holds |
|---|---|
| `a1dcab8c47a9cf118ee400c00c205365` | the file's times and sizes |
| `b503bf5f2ea9cf118ee300c00c205365` | more objects, after 22 bytes: 18 always the same, and their size in 32 bits |
| `3326b2758e66cf11a6d900aa0062ce6c` | title, artist, copyright, comment |
| `40a4d0d207e3d21197f000a0c95ea850` | tags by name |
| `01cd87f451a9cf118ee600c00c205365` | chapters |
| `9107dcb7b7a9cf118ee600c00c205365` | one stream |
| `4052d1861d31d011a3a400a0c90348f6` | codecs' names as text; not read |

The objects inside the second of those:

| Identifier | What it holds |
|---|---|
| `a946437ce0effc4bb229393ede415c85` | the languages |
| `cba5e61472c632438399a96952065b5a` | a stream's bit rate and language |
| `eacbf8c5af5b77488467aa8c44fa4cca` | named values of streams |
| `405a46d1795a3843b71be36b8fd6c249` | in files with several audio streams; not read |

## The file's times and sizes

| Byte of the content | What | Shown by |
|---|---|---|
| 0 | 16 zero bytes | not read |
| 16 | the file's size, 64 bits | equal to it in every file; 0 in one written to a pipe |
| 24 | when it was made, 64 bits, in 100 ns since 1601 | ffprobe's `creation_time` follows it |
| 32 | the number of data packets, 64 bits | equal to it in every file; not read |
| 40 | how long it plays, 64 bits, in 100 ns, the preroll included | ffprobe's duration follows it |
| 48 | another duration, 64 bits | not read |
| 56 | the preroll, in milliseconds: 3100 in every file | every time ffprobe gives moves back by as much as it's raised |
| 60 | zero, 32 bits | not read |
| 64 | flags, 32 bits: 2, or 3 from a pipe | with bit 0 set, ffprobe gives no duration |
| 68 | the size of a data packet, twice, 32 bits each | the packets are that far apart; ffprobe takes the second |
| 76 | a bit rate | not read |

ffprobe gives no duration either where the time played is less than the preroll, or where the file's real
size is off from the one written by a twentieth of the smaller or more. That bound was found by changing
the size in three files until the answer changed:

| Real size | The most added | The most taken off |
|---|---|---|
| 10,329 | 515 | 490 |
| 39,699 | 1,983 | 1,889 |
| 1,780,273 | 89,012 | 84,773 |

Every stream gets this duration. The file's own, by ffprobe, runs from the first stream's start to the
last one's start and that duration. A stream whose start isn't known (see below) lasts as long as the file.

## Streams

| Byte of the content | What | Shown by |
|---|---|---|
| 0 | `c0ef19bc4d5bcf11a8fd00805f5c442b` for video, `409e69f84d5bcf11a8fd00805f5c442b` for audio | ffprobe's stream type |
| 16 | `0057fb20555bcf11a8fd00805f5c442b` for video, `50cdc3bf8f61cf118bb200aa00b4e220` for audio | not read |
| 32 | 8 zero bytes | not read |
| 40 | the setup data's size, 32 bits | |
| 44 | the size of what follows it, 32 bits: 8 for audio, 0 for video | |
| 48 | the stream's number, from 1 | the data packets name the stream by it |
| 50 | 4 zero bytes | not read |
| 54 | the setup data, and what follows it | |

Video's setup data is the width and height (32 bits each, not read), a byte of 2, the size of the rest in 16
bits, and a `BITMAPINFOHEADER` as AVI has, whose own size takes in the codec's setup data after it.
ffprobe's size, codec and setup data follow that structure. Audio's is a `WAVEFORMATEX` as AVI has, and
what follows it is `01`, the block size twice in 16 bits, and `01 00 00`. ffmpeg always writes 1 in the first of those bytes.

Rewritten: with that byte at 2 or more, a frame is stored as that many rows of as many bytes as the first
16-bit number says. ffprobe hands it out column by column, a column being as wide as the second number says:
of 3 rows of 240 bytes in columns of 60, the 60-byte pieces numbered as stored come out as 0, 4, 8, 1, 5, 9, 2,
6, 10, 3, 7, 11. It leaves a frame as stored where the columns don't divide the row, are 0 or are no narrower than
it. It does the same, with an error, where the frame isn't rows times row bytes. The bytes after the two
numbers aren't read.

The identifier at byte 0 can't be another: ffprobe then refuses the file. It passes over bits above the low
7 of the stream's number.

Codecs are named by the same codes and tags as in AVI, and also `WMV3` and `WVC1` (VC-1), `VP80`,
`VP90`, `AV01` and `MPG1`: ffprobe names the codec by each, put in place of a file's own. Windows Media
Audio 1 and 2 are tags 0x0160 and 0x0161. E-AC-3 comes as `WAVEFORMATEXTENSIBLE` with an identifier in
place of a tag.

H.264 has start codes, and the code `H264`; copied from MP4 it keeps the code `avc1`, its `avcC` record
as setup data, and a length before each NAL unit.

A stream's bit rate and language: the bit rate is at byte 16 (32 bits; ffprobe's `bit_rate` follows it
unless it's 0), the stream's number at 48 and the place of its language in the list at 50 (16 bits
each). Two 16-bit counts at 60 and 62 are always 0 in ffmpeg's files. The rest isn't read. The list of languages is a 16-bit count, then for each a byte for its size and UTF-16 text ending in
a zero. ffmpeg writes two-letter codes (`en` for `eng`), and nothing for one it has no such code for.

Rewritten: the two counts are of what follows them. Each of the first is 2 bytes not read, a 16-bit size and that
many bytes. Each of the second is 18 bytes not read, a 32-bit size and that many bytes. ffprobe
refused the file with any other number of zero bytes from 0 to 60 put there, and with a size raised it took exactly as many
more. Objects can follow, and are passed over, but for a stream's own: moved there from the header, it's read as
in the header.

Named values: a 16-bit count, then for each 16 bits not read, the stream's number, the name's size in
bytes, the value's type (3 is a 32-bit number) in 16 bits each, the value's size in 32, the name in UTF-16 and the
value. `AspectRatioX` and `AspectRatioY` are the shape of a pixel; ffprobe takes them over a codec's own.

## Tags and chapters

The first tag object is five 16-bit sizes, then the texts in UTF-16: ffprobe's `title`, `artist`, `copyright`
and `comment`, and a fifth it doesn't show. The second is a 16-bit count, then for each the name's
size (16 bits), the name in UTF-16, a 16-bit type, the value's size (16 bits) and the value. ffmpeg only writes
type 0, text. A name given twice, whatever its letter case, keeps the later value, and an empty one isn't shown.
ffprobe names these otherwise than the file:

| In the file | By ffprobe |
|---|---|
| `Author` | `artist` |
| `Description` | `comment` |
| `WM/AlbumArtist`, `WM/AlbumTitle` | `album_artist`, `album` |
| `WM/Composer`, `WM/Genre`, `WM/Language`, `WM/Publisher` | `composer`, `genre`, `language`, `publisher` |
| `WM/EncodedBy`, `WM/EncodingSettings` | `encoded_by`, `encoder` |
| `WM/PartOfSet` | `disc` |
| `WM/TrackNumber` | `track` |

Chapters: 16 bytes not read, a 32-bit count, 16 bits not read, 16 bits always 0 in ffmpeg's files, then for each 8 bytes not read, the start in
100 ns (64 bits, the preroll included), 10 bytes not read, the title's length in UTF-16 units with its
ending zero (32 bits), and the title. ffprobe ends each where the next starts, and the last at the file's end. Rewritten: the 16 bits before the first chapter are a size, and as many bytes
follow them.

## Data packets

The data object has 26 bytes that aren't read, the number of packets in the middle, then the packets, each
of the size the header gives. Its own size bounds them. In a file written to a pipe that size is 50, the
object without its packets, and the packets run on to the index or the end of the file.

This is what ffmpeg writes:

| What | Bytes | Values |
|---|---|---|
| Start | 3 | `82 00 00` |
| Layout | 1 | 0x00, 0x01, 0x08, 0x09, 0x11: bit 0, the payloads are counted; 0x08 and 0x10, the unused bytes' number takes one byte or two |
| | 1 | 0x5D |
| Unused bytes at the packet's end | 0, 1 or 2 | |
| A time and a duration | 4 and 2 | not read |
| The number of payloads, where counted | 1 | low 6 bits; the top two were always `10` |

Each payload:

| What | Bytes | Values |
|---|---|---|
| The stream's number, and 0x80 for a keyframe | 1 | |
| The frame's number, going round after 255 | 1 | |
| Where in the frame the data goes | 4 | |
| | 1 | 8 |
| The frame's size | 4 | |
| Its time in milliseconds, the preroll included | 4 | |
| The data's size, where the payloads are counted | 2 | otherwise it runs to the unused bytes |

Every payload of every file ended exactly where the packet's used bytes do, and the frames put together
this way had the stream, time, size, place and data of ffprobe's packets, whose place is that of the data
packet a frame starts in. ffprobe marks every audio frame a keyframe, whatever its bit. It splits FLAC again by
its own frames, so its times and places there are a frame off. A last packet the file cuts short still gives
ffprobe the payloads in the part that's there.

### Packets laid out otherwise

All of this is from rewritten files. Every bit of the first five bytes and of the count was changed in turn, with
fields of 1, 2 and 4 bytes put in or taken out at each place, until ffprobe gave the frames again. Then every width was tried for
each field found.

A width is two bits: 0 for no field, 1, 2 and 3 for 1, 2 and 4 bytes.

| Byte | Bits | What they choose |
|---|---|---|
| Start | 7 | there is a start; without it, the byte is the layout |
| | 0 to 3 | how many bytes follow it, 0 to 15, not read |
| | 5, 6 | ffprobe reads no packet with one set |
| Layout | 0 | the payloads are counted; if not, there's one |
| | 1, 2 | the width of a field not read, before the unused bytes' number |
| | 3, 4 | the width of the unused bytes' number |
| | 5, 6 | the width of the packet's own size, before both |
| The one after | 0, 1 | the width of the byte count, 8 from ffmpeg, before a frame's size and time |
| | 2, 3 | the width of the payload's place in its frame |
| | 4, 5 | the width of the frame's number |
| The payloads' number | 6, 7 | the width of the data's size; ffprobe reads nothing with 0 |

The other bits (4 of the start, 7 of the layout, 6 and 7 of the byte after) changed nothing.

A packet that gives its size has its unused bytes counted back from there. The next one starts after that
size or after the least size in the header, whichever is more. One that doesn't takes the most size in the header.
Where packets start with `82 00 00`, ffprobe also looks for the next such start past bytes that aren't one, which Pieria
doesn't. In files that mix packets with that start and others, it loses some of the others. Pieria reads them.

The byte count before a frame's size and time:

- 8 or more: the bytes after the first 8 aren't read.
- 0: the size and time are left out. It works in a part after a frame's first. In the first, ffprobe refuses it.
- 1: the payload holds whole frames. The field for the place in the frame is the first one's time, and the one byte
  counted is how many milliseconds later each next one is. The data is, for each, a byte for its size and
  the frame. A size of 0 ends them. ffprobe leaves out a last frame of 4 bytes or fewer after others; Pieria gives it.
- 2 to 7: ffprobe refuses it.

The parts of a frame after its first can come in any order. With one missing, given twice, giving another size for
the frame, or after the next frame's start, that frame is lost. The time is the first part's. A payload of a stream the header doesn't
describe is passed over.

The bytes a stream's details announce for each payload (16 bits, in the second list above) don't change what ffprobe gives.

## Times

A frame's time is when it's decoded: for H.264, for VC-1's Advanced profile and for MPEG-4 Part 2 with
B-frames, ffprobe gives it as the decode time and no presentation time, and no start for the stream. ffmpeg's
decoder shows an H.264 stream's first frame as many frames later as its parameter sets say it reorders
(80 ms for two frames at 25 a second), and the others in their order after it.

For MPEG-1, MPEG-2, MPEG-4 Part 2 with B-frames and VC-1's Advanced profile, the decoder shows a later keyframe
when the next frame that isn't a B-frame is decoded: 236 keyframes of 236.

### Every frame's

The times ffmpeg's decoder gives every frame, over files of 288 frames copied into ASF by ffmpeg, with
B-frames and without, and files laid out by hand:

- H.264 and HEVC: the n-th frame shown has the time of frame n plus the frames reordered. An H.264 stream without a VUI
  doesn't say how many; ffmpeg's times then match the most its frames were seen to be reordered by.
- MPEG-1 and MPEG-2: a B-frame has its own time, and any other the next such frame's. The file's first frame has
  its own time, also where B-frames follow it. A sequence that says it's of low delay has every frame at its own time.
- MPEG-4 Part 2: the same, but for the first frame, which is no exception. Without a B-frame in the stream and
  with the header saying there is none, every frame has its own time. Where the header says nothing and a B-frame
  comes, ffmpeg gives one frame twice.
- VC-1's Advanced profile, and Main where it says it has B-frames: as MPEG-4 Part 2.
- VP8, VP9 and AV1: every frame has its own time.
- The frames the end leaves without a time have none from ffprobe.

A chunk of packed MPEG-4 Part 2 keeps its frames together. ffmpeg's writer leaves out the empty frames
that stand for the packed ones, and its decoder gives both frames of one chunk the same time.

ffmpeg names HEVC `HEVC` when it's asked for by that code, and also reads `H265`. Its writer has no code of its
own for it, nor does it write the parameter sets apart, so they're in the first keyframe. The Advanced profile's
frames may come without the start code before them: ffprobe's decoder gives the same frames with it and without.

With `-skip_frame nokey`, ffmpeg gives a keyframe the time of the next keyframe's packet, not the time it's shown at
when every frame is decoded.

No frame rate is stored. ffprobe works one out from the times. Over the random files, it gave the
rate the times fit best, but for clips of a few frames and for two low rates in MPEG-2 and MPEG-4 Part 2, which it
doubled.

## Index

16 zero bytes, the time from one entry to the next (64 bits, in 100 ns; always a second), the most packets
any entry has (32 bits), the number of entries (32 bits), then for each a packet's number (32 bits) and a number
of packets (16 bits). Entry `k` names the packet where the last video keyframe at or before `k` seconds,
preroll included, starts, and how many it takes: checked against every entry of five files. A file has one
index, which doesn't say what stream it's for. ffprobe's packets are the same without it.

## Not shown

- How an encrypted file is marked. Each bit of the header and the first packet was flipped in two files, 20,416
  copies in all, and ffprobe never spoke of encryption or protection. Since it passes over an object it doesn't know, a file
  that only such an object marks as encrypted reads like any other.
- Bits above the low 7 of a stream's number, and other kinds of stream. ffmpeg never sets those bits, and ffprobe passing over
  them doesn't say whether they change what the stream's data is.
- Where the packets end in a file written to a pipe, when an object other than an index follows them.
- Script commands, and tags that aren't text.

ffmpeg's `asf_stream` output frames the packets another way and starts with other bytes.
