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
since ffprobe lists them and hosts pass its stream numbers to ffmpeg. For the same reason numbers
ffprobe lists nothing for come after all others, as `ps.` and the number: they are named so that
nothing in a file goes unsaid.

Private stream 1 that has AC-3 or E-AC-3 without DVD's number and header, as transport streams
have it, is read as stream 0x80, ffprobe's number for it. A packet that starts with the sync word
and a frame's header tells it, and then all of private stream 1 is taken to be that audio, since
its packets can start within a frame, with any byte. The sync word without a header after it is
the number 0x0B.

Codecs are told from each stream's own first packets: video by its first sequence header, with
MPEG-2's extension or without (MPEG-1), or an H.264 or HEVC parameter set; MPEG audio by the layer of a frame another follows, since a cut file starts within
one; AAC by ADTS or LOAS frames. DVD's private streams are named by their numbers as ffprobe
names them: AC-3 (E-AC-3 where its frames are), DTS, LPCM and subpictures. Where the first 8
packets of a video stream don't hold its headers, one walk of the file's first 16 MiB looks for
all such streams' and stops once they're found. What isn't told is
named `ps.` and its number in hex, for the fallback. A video stream's rate, base and average, is
its sequence header's: a program stream may give a time once for several frames, so their gaps
don't tell it.

Times are on one timeline. They count on across the 33-bit clock's wrap, and a file whose first
time is in the clock's last 60 seconds starts below zero, as ffprobe counts it. A pack whose
clock reference goes back by more than half a second starts the clock again, as in VOB files
joined end to end, and its times go on from where the piece before it ended. One damaged reference
goes back too, so a stream's presentation times have to bear the restart out: by going back at
least half as far, or half a second. Subpictures' don't count, as they come now and then. ffprobe gives such
a file its last piece's length or thereabouts. The first 8 MiB are checked pack by pack; past
them 32 packs evenly spread are looked at and a restart between two is found by bisection. So a
piece shorter than a 32nd of the file can go unseen, and at most 64 restarts are followed. A
clock that jumps ahead is taken as it says, since nothing tells a cut from a pause. Times are told
apart within half the clock's range of a reference, 13 hours, so a new reference is taken each 6.6
hours, and a file can last for days. The file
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

Update 2026-12-28

MPEG-1's system streams are read too, their packs and packets laid out as observed in ffmpeg's files
(`docs/observations/mpeg1.md`), not from the paid standard, as `mp3-and-aac-sources.md` says for other
formats. Each pack and packet says by its first bits which kind it is. Why: `.mpg` files from before
DVD, and ffmpeg's own by default, are these.
