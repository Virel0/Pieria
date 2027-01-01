# Tags in WAV, AIFF and WavPack files, as ffmpeg reads them

None of these formats says what a tagger should write: WAV files carry RIFF `INFO` texts, a
broadcast extension and ID3v2 tags, AIFF files their own text chunks and ID3v2 tags, WavPack files
APE and ID3v1 tags. What follows was learned on 2027-01-01 from ffprobe and ffmpeg 9.0.2 as black
boxes, over about 600 files put together by hand, and some written by ffmpeg and WavPack's tools
(5.9).

## WAV, RF64 and BW64

An `INFO` list's texts (Microsoft and IBM's Multimedia Programming Interface and Data
Specifications 1.0), 57 codes tried one by one:

- `IART` artist, `ICMT` comment, `ICOP` copyright, `ICRD` date, `IGNR` genre, `ILNG` language,
  `INAM` title, `IPRD` album (in AVI files product), `IPRT` and `ITRK` track, `ISFT` encoder, `ISMP`
  timecode, `ITCH` encoded_by, in either letter case. Any other by its code (`IKEY`, `ISBJ`, `ISRC`).
- A text ends at its first zero byte or its chunk's end. Spaces around it stay, and an empty one
  gives an empty tag. Of one name given twice, the last.
- Bytes that aren't UTF-8 are passed on as they are, so that `Café` in Latin-1 or Windows-1252
  comes out broken in every target.
- A text of odd length without its pad byte: the next is still read, the first taking its first
  letter along (`abcI`).
- A text longer than its list ends the reading; a list longer than the file gives what is there.
- The list counts before the sound or after it, and whatever the RIFF size says. After a data chunk
  of size 0 or 0xFFFFFFFF (without a `ds64`) nothing is read: the sound runs to the end.

The broadcast extension `bext` (EBU Tech 3285): description as comment, originator as encoded_by,
`originator_reference`, origination date as date, origination time as `creation_time`,
`time_reference` (0 included), from version 1 `umid` in hexadecimal (32 bytes where the other 32 are
zero, none where all are) and `coding_history`. A chunk too short for them has ffmpeg read on into
the next. `iXML` and `cart` chunks give nothing.

An ID3v2 tag in a chunk `id3 ` or `ID3 `, before or after the sound, is read by its own length,
not the chunk's. Zeros before it, a tag outside a chunk and an ID3v1 tag at the end give nothing.

## AIFF and AIFF-C

- `NAME` title, `AUTH` author, `(c) ` copyright and `ANNO` comment (Apple's AIFF 1.3), in capitals
  only; of several, the last. `COMT` gives nothing. Bytes that aren't UTF-8 are passed on.
- An ID3v2 tag in a chunk `ID3 `, not `id3 `.
- Chunks past the size `FORM` gives aren't read.

## Where a name comes from several chunks

Which value ffprobe gives follows no rule a host could use. An `INFO` title and then an ID3v2 title
gave the ID3v2 tag's in a file of five tags, and the `INFO` list's in one of ten; an ID3v2
comment never took the place of an AIFF annotation.

## WavPack

- An APE tag as `ape-tags.md` says: `Title`, `Year` and `Album Artist` by those names, a text's first
  value only. Nothing after a name that isn't ASCII.
- An ID3v1 tag at the very end: title, artist, album, date, comment, track (ID3v1.1) and genre, without
  the spaces after them; empty fields give no tag. Where there is one, the APE tag before it isn't
  read at all.
- An ID3v2 tag after the sound isn't read, nor are the chunks of a WAV file that `wavpack` packed
  (it keeps them for unpacking).

## ID3v1's genres

Numbers 0 to 191 have names, read one by one from an ID3v1 tag and as `(N)` from an ID3v2 genre
frame, the same in both; 192 to 255 give none in the first and stay as written in the second.

## Where Pieria differs

Over 76 sources (each kind of tag and each pair, with plain, non-ASCII, empty, very long and odd
values, and files ffmpeg and WavPack's tool wrote) converted to five targets, these are all the
differences of the 380 pairs of files:

- **One name in several places.** Pieria's order is fixed (`docs/decisions/tag-copying.md`).
- **Text that isn't UTF-8** is read as Windows-1252, so `Café` and `€` come out right.
- **A WavPack file's APE tag** is read where an ID3v1 tag follows, which gives only what the APE
  tag leaves out.
- **Several values** of an APE text are joined by `;`.
- **ID3v2.3's `TYER`** with a whole date in it is the date; ffmpeg calls it `TYER`.
- **Empty values**: an ID3v2 comment or `TXXX` frame without text gives no tag, and an `INFO` comment takes its
  place; ffmpeg writes an empty one in MP3 files. Empty texts stay out of M4A files in both.
- **`creation_time`**: ffmpeg makes a broadcast file's time of day a time today. Pieria copies it.

Not met in that comparison: the tags of chunks past a wrong `FORM` size, an `id3 ` chunk in an
AIFF file, texts after one of odd length (ffmpeg's extra letter is left out), and genre 133, which
Pieria gives the name Winamp changed it to, are read as the list above and `tag-copying.md` say.
