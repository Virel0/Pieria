# Nero's MP4 chapter list, as observed

Nero's chapter list has no published specification. What follows was learned from ffmpeg 9.0.2
as a black box: the `chpl` atom its MP4 and M4A writer puts in the movie's user data (`moov`'s
`udta`) beside a QuickTime chapter track, and what ffprobe 9.0.2 reads from files holding only a
`chpl` atom, written by hand into M4A files ffmpeg made without chapters
(`crates/pieria-probe/tests/files/make.sh`, `chapters-nero0.m4a` and `chapters-nero1.m4a`).

## The atom

- A version byte and three bytes of flags, all zero but the version, as ISO's full atoms start.
  ffmpeg writes version 1.
- In version 1, four more bytes, zero in every file ffmpeg wrote. In version 0 they're absent:
  ffprobe read the same chapters from both layouts.
- One byte, the number of chapters (2 for two chapters).
- Each chapter: its start as an unsigned 64-bit big-endian count of 100-nanosecond units
  (1.5 s was 15,000,000), then one byte giving its title's length, then the title in UTF-8,
  without a terminating zero. ffmpeg wrote `Second part` as length 11 and its 11 bytes.

## What ffprobe makes of it

- Each chapter ends where the next starts, and the last where the file does: three chapters
  from 0, 1.5 and 2.5 s in a 3 s file gave 0 to 1.5, 1.5 to 2.5 and 2.5 to 3.0 s.
- A title in UTF-8 beyond ASCII (`Lëtzte`) came through as written.
- With a QuickTime chapter track as well, ffprobe gave the chapter track's titles: changing a
  title in the `chpl` atom alone changed nothing.
