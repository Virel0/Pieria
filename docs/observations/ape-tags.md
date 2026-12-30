# APE tags, as ffmpeg reads them

Monkey's Audio and Musepack files carry their tags after the sound. What follows was learned on 2026-12-29 from
tags written by Monkey's Audio's tool (version 13.74), Musepack's encoder (1.30.1) and by hand, each read back with ffprobe
9.0.2 as a black box.

## The layout

A footer of 32 bytes ends the tag. All numbers are 32 bits, little-endian:

| Bytes | What |
| --- | --- |
| 0 to 7 | `APETAGEX` |
| 8 to 11 | version: 2000, or 1000 in old files |
| 12 to 15 | length of the items and the footer |
| 16 to 19 | how many items there are |
| 20 to 23 | flags, such as whether a header like the footer comes before the items |
| 24 to 31 | zeros |

Each item is the length of its value, flags, its name ended by a zero byte, and the value. Bits 1
and 2 of the flags say what the value is: 0 a text in UTF-8, 1 data, 2 a link. A text can hold
several values, a zero byte between them. A picture is data named `Cover Art (Front)` or the
like: a file name ended by a zero byte, then the picture.

## What ffprobe gives

- Names and values as the file has them, letter case, surrounding spaces and empty values
  included. `Track`, `Year` and `Album Artist` aren't renamed.
- Of a name given twice, letter case aside, the last.
- No more items than the footer counts, and fewer where it counts too many.
- A link's text, and a text's first value where it holds several.
- A picture as a stream of its own, its codec by the ending of its file name. Other data as an
  attachment.
- The tag whether or not it has a header, and of version 1000 as of 2000.
- Nothing where an ID3v1 tag follows the APE tag, and nothing of an ID3v1 tag alone.

## Where Pieria differs

- An APE tag before an ID3v1 tag is read. Taggers write both.
- Several values of one text are joined by `;`, as those of a repeated Vorbis comment are, where
  ffprobe drops all but the first.
- A picture's kind is told by its first bytes, not by its file name.
- `Encoder` isn't given, as of other files' tags, and data that isn't a picture isn't listed.
- A file that starts with an ID3v2 tag is read, and has its tags if there's no APE tag. ffprobe
  doesn't open one.

Converted with `--copy-tags`, a file with 12 tags gave the same tags as ffmpeg's `-map_metadata 0`
in FLAC, ALAC, AAC, MP3 and Opus files, but for the several values and the encoder's name.
