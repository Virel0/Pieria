# AVI, as ffmpeg writes it and ffprobe reads it

Microsoft's AVI documents and OpenDML 1.02 name some values without giving them, and leave open
how a reader times some chunks. `pieria-avi` takes these from files ffmpeg's AVI writer made and
ffprobe's reading of the same files, both run as black boxes; no program's AVI code was read.

## Files observed

ffmpeg 9.0 encodes of `testsrc2` and `sine`: H.264 (libx264) with MP3, AAC and PCM; MPEG-4
Part 2 (ffmpeg's `mpeg4`) with AC-3 and MP2; Motion JPEG with PCM, mono and 5.1, 16-bit and
24-bit, and float; files with dropped frames; and a 1.8 GB H.264 and MP3 file, past the 1 GB
point where ffmpeg starts OpenDML's continuation. Some were then changed by hand: the index
renamed `JUNK`, the offsets moved, the offsets counted from the file's start, a stream's
`dwStart` set, and the file cut short. `crates/pieria-avi/tests/files/make.sh` makes the small
ones.

## What was observed

| What | Observed | Confirmed by |
|---|---|---|
| `idx1`'s keyframe flag (`AVIIF_KEYFRAME`) | `0x10` | set on exactly the chunks ffprobe marks as keyframes, in every file |
| `idx1`'s offsets | count from the first `movi` list's type to the chunk's header | the code at each offset is the entry's own |
| An empty video chunk | a frame left out: ffmpeg writes one per dropped frame, and ffprobe's next packet comes a frame later | the frames dropped on purpose |
| An empty audio chunk | takes no time: ffprobe's next packet keeps the count going, and `dwLength` counts the empty chunks | ffmpeg writes some among MP3 and AC-3 chunks |
| `dwStart` | moves every packet of its stream by that many ticks | the start set by hand |
| A PCM chunk | ffprobe hands a large one out as packets of 128 sample frames; the times and bytes are the chunk's | 5.1 PCM |
| OpenDML | a super index in each stream list, its standard indexes (`ix00`, `ix01`) at the end of each part's `movi` list, `idx1` for the first part only, `dmlh` counting every stream's chunks together | the 1.8 GB file: all 8,001 packets the same as ffprobe's, from OpenDML, from `idx1` with the second part walked, and from a walk alone |
| `vprp`'s frame aspect ratio | across in the high word, down in the low: `0x00040003` for 4:3, `0x00100009` for 16:9 | ffprobe's sample aspect ratio follows a changed value |

ffmpeg 9.0's empty audio chunks follow the stream's first chunk, in files with pictures at 25 a second:

| File | Empty chunks | First picture, by ffprobe |
|---|---|---|
| Sound and pictures start together, no B-frames | none | 0 s |
| The same, H.264 with `-bf 2` | 3, in MP3 (72 ms) and in AC-3 (96 ms) | 0.080 s |
| The same, MPEG-4 Part 2 with `-bf 2` | 2, in AC-3 (64 ms) | 0.040 s |
| Sound 0.5 s late, no B-frames | 20 in MP3, 15 in AC-3 (0.48 s) | 0 s |

`dwLength` counts them all. It is 0 in a file whose writer was stopped, and 2³⁰ in one written to a
pipe. That those of the second and third rows make up for the pictures' reordering delay is
inferred from the counts.

## Audio in chunks cut anywhere

20 s streams from ffmpeg 9.0's encoders (MP3 at a constant and a variable rate, MP2, AC-3, DTS, AAC
raw and in ADTS, and PCM of every size), put into AVI files by a script that cuts them into chunks
of any length and sets every header field. ffmpeg's decoded samples and ffprobe's packet times:

| What | Observed |
|---|---|
| Compressed streams with a sample size of 1, cut anywhere | the raw stream's samples, every frame; an MP3 encoder's delay isn't dropped |
| Their times | the byte a frame starts at, over the header's bytes a second; no other clock |
| A header with the wrong byte rate, or an average one over a variable rate | times off by as much (22.46 s at the end of 20 s), the samples the same |
| AAC with ADTS headers, tags 0x00FF and 0x1600, cut anywhere | decoded whole |
| PCM chunks that aren't whole samples of every channel | the bytes left at a chunk's end dropped, the next chunk read from its start |
| PCM with a sample size of 0 or 1 | the same samples |
| `dwInitialFrames` | changes no time |
| Two or three frames to a chunk of a stream whose sample size is 0 and tick one frame, in every codec, AAC without headers among them | every frame decoded |
| `idx1` wrong or ended half way through | every sample still decoded, the chunks found by walking the data |

## Codes and codecs

ffprobe names a stream's codec by the code ffmpeg wrote, whatever its case, for these codes:

| Codec | Video codes (`biCompression`) |
|---|---|
| H.264 | `H264`, `X264`, `AVC1`, `DAVC`, `VSSH` |
| HEVC | `HEVC`, `H265`, `HEV1`, `HVC1` |
| MPEG-4 Part 2 | `XVID`, `DIVX`, `DX50`, `FMP4`, `MP4V`, `3IV2`, `M4S2`, `MP4S`, `XVIX`, `BLZ0`, `DXGM`, `RMP4`, `SEDG`, `UMP4` |
| MPEG-2 video | `MPG2`, `MPEG` |
| Motion JPEG | `MJPG`, `DMB1`, `LJPG`, `JPGL` |

| Codec | Audio tags (`wFormatTag`) |
|---|---|
| PCM | 1, 3 (float), and 0xFFFE with either as its sub-format |
| MP2 | 0x0050 |
| MP3 | 0x0055 |
| AC-3 | 0x2000 |
| DTS | 0x2001 |
| AAC | 0x00FF, 0x706D, 0x1600, 0x1610, 0xA106, 0x4143, its AudioSpecificConfig after the structure |

ffmpeg writes MP3, AAC and AC-3 a frame per chunk with a sample size of 0 and a tick of one
frame (1152, 1024 and 1536 samples over the sample rate), and PCM with a sample size of its block.

## MPEG-4 Part 2 frames

Its specification is a paid ISO standard, so only what decides keyframes and packing was taken:
a frame starts with `00 00 01 B6`, and the top two bits of the next byte were 0 in every frame
ffprobe marks as a keyframe, 1 in P frames and 2 in B frames, as ffprobe's `pict_type` named them.
A chunk with two such starts holds two frames, as DivX's packed bitstream stores a P frame with
the B frame shown before it.

A picture that is marked not coded, a header and nothing more, stands in for a frame packed into the chunk
before it, as a chunk of no bytes does. ffmpeg's decoder takes packed chunks apart only where the user
data names DivX with a `p` after its build (`DivX503b1393p`), and loses the second frame of each chunk
otherwise; the crafted files of `crates/pieria-cli/tests/files/pack_mpeg4.py`, whose user data says so, it
shows as the file they were packed from. Told so, it still loses frames where a chunk of no bytes stands in.

ffmpeg's times for MPEG-4 Part 2 in AVI put a B-frame at its own chunk's place and a reference frame at the
next reference's, a frame later throughout than Pieria's, which start at 0: where three frames were
dropped, both show the frame before them for as long.

## Tags

ffmpeg writes a file's tags as an `INFO` list after its headers, a chunk of text each, ending at a zero
byte. ffprobe, over ffmpeg's own file and ones put together with 36 codes and odd texts:

- names `IART` artist, `ICMT` comment, `ICOP` copyright, `ICRD` date, `IGNR` genre, `ILNG` language,
  `INAM` title, `IPRD` product, `IPRT` and `ITRK` track, `ISBJ` subject, `ISFT` software, `ISMP` timecode
  and `ITCH` encoded_by, and gives any other by its code;
- takes a code in lower case for the same one, the last of two with the same name, and an empty text;
- drops the spaces around a text, and passes on bytes that aren't UTF-8 as they are. Pieria reads such a
  text as Latin-1.
