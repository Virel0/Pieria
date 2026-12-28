# ASF, as ffmpeg writes it and ffprobe reads it

The specification of ASF isn't free to use, so `pieria-asf` was written from what follows alone: files
ffmpeg made, compared byte by byte as one thing at a time was changed, and ffprobe's answers about
them and about copies with bytes changed by hand. Both programs were run as black boxes. No
specification, transcription of one or other program's code was read. The names used here for the
parts of a file (header, data packet, payload, preroll) are ours for what was seen, not a source.

"Not read" below means ffprobe answered the same whatever the bytes held, and Pieria leaves them
alone too.

## Files observed

ffmpeg 9.0 encodes of its own test pictures and tones, about 90 files: WMV 1 and 2, MS-MPEG-4 v3,
Motion JPEG, H.264, MPEG-4 Part 2, MPEG-1 and MPEG-2 video, H.263+ and FLV's; Windows Media Audio 1 and 2,
MP3, MP2, AAC, AC-3, E-AC-3, DTS, FLAC, PCM and ADPCM; with and without B-frames; from 5 to 60 frames
a second and up to 30 seconds; data packets of 100 to 65,536 bytes; up to three streams; languages, tags
and chapters; files written to a pipe; VC-1 and H.264 copied from Matroska and MP4. Then 60 more with
everything chosen at random, to check the result. `crates/pieria-asf/tests/files/make.sh` makes the
small ones the tests read.

ffmpeg refused to write HEVC, Opus, Vorbis, TrueHD, ALAC and WavPack.

## Objects

Every number is little-endian. A file is a run of objects: a 16-byte identifier, a 64-bit size that
counts these 24 bytes, and the content. With an identifier changed, ffprobe passes over the object,
or refuses the file where it's the header or the kind of a stream. The first object is the header, the
second holds the data packets, and files with video end with an index.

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
what follows it is `01`, the block size twice in 16 bits, and `01 00 00`. With the first of those bytes at 2 to
5, ffprobe reports a packet size that doesn't match its "span": the audio would be spread over several
frames, which ffmpeg never writes.

Codecs are named by the same codes and tags as in AVI, and also `WMV3` and `WVC1` (VC-1), `VP80`,
`VP90`, `AV01` and `MPG1`: ffprobe names the codec by each, put in place of a file's own. Windows Media
Audio 1 and 2 are tags 0x0160 and 0x0161. E-AC-3 comes as `WAVEFORMATEXTENSIBLE` with an identifier in
place of a tag.

H.264 has start codes, and the code `H264`; copied from MP4 it keeps the code `avc1`, its `avcC` record
as setup data, and a length before each NAL unit.

A stream's bit rate and language: the bit rate is at byte 16 (32 bits; ffprobe's `bit_rate` follows it
unless it's 0), the stream's number at 48 and the place of its language in the list at 50 (16 bits
each). Two 16-bit counts at 60 and 62 are always 0; with another value ffprobe misreads what comes after. The
rest isn't read. The list is a 16-bit count, then for each a byte for its size and UTF-16 text ending in
a zero. ffmpeg writes two-letter codes (`en` for `eng`), and nothing for one it has no such code for.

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

Chapters: 16 bytes not read, a 32-bit count, 32 bits always 0, then for each 8 bytes not read, the start in
100 ns (64 bits, the preroll included), 10 bytes not read, the title's length in UTF-16 units with its
ending zero (32 bits), and the title. ffprobe ends each where the next starts, and the last at the file's end.

## Data packets

The data object has 26 bytes that aren't read, the number of packets in the middle, then the packets, each
of the size the header gives. Its own size bounds them. In a file written to a pipe that size is 50, the
object without its packets, and the packets run on to the index or the end of the file.

| What | Bytes | Values seen |
|---|---|---|
| Start | 3 | `82 00 00` |
| Layout | 1 | 0x00, 0x01, 0x08, 0x09, 0x11: bit 0, the payloads are counted; 0x08 and 0x10, the unused bytes' number takes one byte or two |
| | 1 | 0x5D |
| Unused bytes at the packet's end | 0, 1 or 2 | |
| A time and a duration | 4 and 2 | not read |
| The number of payloads, where counted | 1 | low 6 bits; the top two were always `10` |

Each payload:

| What | Bytes | Values seen |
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

## Times

A frame's time is when it's decoded: for H.264, for VC-1's Advanced profile and for MPEG-4 Part 2 with
B-frames, ffprobe gives it as the decode time and no presentation time, and no start for the stream. ffmpeg's
decoder shows an H.264 stream's first frame as many frames later as its parameter sets say it reorders
(80 ms for two frames at 25 a second), and the others in their order after it.

For MPEG-1, MPEG-2, MPEG-4 Part 2 with B-frames and VC-1's Advanced profile, the decoder shows a later keyframe
when the next frame that isn't a B-frame is decoded: 236 keyframes of 236.

No frame rate is stored. ffprobe works one out from the times. Over the random files, it gave the
rate the times fit best, but for clips of a few frames and for two low rates in MPEG-2 and MPEG-4 Part 2, which it
doubled.

## Index

16 zero bytes, the time from one entry to the next (64 bits, in 100 ns; always a second), the most packets
any entry has (32 bits), the number of entries (32 bits), then for each a packet's number (32 bits) and a number
of packets (16 bits). Entry `k` names the packet where the last video keyframe at or before `k` seconds,
preroll included, starts, and how many it takes: checked against every entry of five files. A file has one
index, which doesn't say what stream it's for. ffprobe's packets are the same without it.

## Not seen

ffmpeg never wrote, so nothing here says how to read: encrypted files, script commands, data packets of other
layouts or of several sizes, several frames packed into one payload, audio spread over frames, and tags that
aren't text. Its `asf_stream` output frames the packets another way and starts with other bytes.
