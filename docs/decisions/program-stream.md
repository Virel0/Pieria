Decision: Pieria reads MPEG program streams (`.mpg`, `.mpeg`, `.vob`) with its own reader, the
`ps` module of `pieria-ts`, written from ITU-T H.222.0's pack, system header and PES packet, and
`pieria probe` describes them. It is a module there and not a crate of its own because the two
kinds of stream are one specification's, with the same PES header and clock, which stay private
to the crate that way.

A file is a program stream if it starts with a pack. The first 8 MiB give its streams, in the
order their first packets come, and the last 4 MiB each one's latest time, and any stream first
seen there, listed after the others. ffprobe read about 5 MB from the start in the files
observed, so Pieria can list a subtitle stream that starts between the two, always after those
ffprobe lists. After bytes that belong to no packet, the reading goes on from the next pack.

DVD's numbers in private stream 1, its audio headers and its navigation packets aren't in
H.222.0 and were learned from files ffmpeg wrote and from ffprobe's answers for crafted ones
(`docs/observations/program-stream.md`). A stream's ID is ffprobe's: 0x100 and the PES stream ID,
or its number in private stream 1. DVD's navigation packets are listed as a stream, `ps.1BF`,
since ffprobe lists them and hosts pass its stream numbers to ffmpeg.

Codecs are told from each stream's own first packets: video by its first sequence header, with
MPEG-2's extension or without (MPEG-1), or an H.264 or HEVC parameter set, looked for in its
first 4 MiB; MPEG audio by the layer of a frame another follows, since a cut file starts within
one; AAC by ADTS or LOAS frames. DVD's private streams are named by their numbers as ffprobe
names them: AC-3 (E-AC-3 where its frames are), DTS, LPCM and subpictures. What isn't told is
named `ps.` and its number in hex, for the fallback. A video stream's rate, base and average, is
its sequence header's: a program stream may give a time once for several frames, so their gaps
don't tell it.

Times are on one timeline. They count on across the 33-bit clock's wrap, and a file whose first
time is in the clock's last 60 seconds starts below zero, as ffprobe counts it. A pack whose
clock reference goes back by more than half a second starts the clock again, as in VOB files
joined end to end, and its times go on from where the piece before it ended. ffprobe gives such
a file its last piece's length or thereabouts. The first 8 MiB are checked pack by pack; past
them 32 packs evenly spread are looked at and a restart between two is found by bisection. So a
piece shorter than a 32nd of the file can go unseen, and at most 64 restarts are followed. A
clock that jumps ahead is taken as it says, since nothing tells a cut from a pause. The file
lasts from its earliest stream's first time to its latest stream's end, each counted as
`probe-report.md` counts a transport stream's.

Refused as unsupported: scrambled streams, as copy-protected DVDs have; and MPEG-1's system
stream, whose packs and packets another, paid standard defines, and which ffmpeg writes to `.mpg`
unless told otherwise. A program stream map isn't read, so no language is given: no tool at hand
writes one, and ffprobe gave none for the languages asked for.

Why: Hosts keep `.mpg` and `.mpeg` files in their libraries, and each went to ffprobe because
Pieria knew no program stream. Reading the ends of the file keeps a probe quick on a DVD's
gigabyte files. A length of one part, for a file of several, would put its end at the wrong
place for playback and resuming, so the difference from ffprobe is kept.

Date: 2026-12-24
