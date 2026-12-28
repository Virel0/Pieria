Decision: Pieria reads ASF files (`.wmv`, `.wma`, `.asf`), without writing them, with its own code in a
crate of its own, `pieria-asf`, written from observation alone: files ffmpeg wrote and ffprobe's answers about
them and about copies with bytes changed by hand, recorded in `docs/observations/asf.md`. No specification
of ASF, transcription of one or other program's code was read.

What ffmpeg was never seen to write is refused as unsupported, not guessed at: an object of an unknown kind in
the header or before the data (one may say the file is encrypted), a stream of another kind than video or
audio, audio spread over frames, data packets of different sizes, and packets or payloads of any other
layout. A host then hands the file to another tool. This refuses many files other encoders made, such as
those of Windows Media Encoder, whose headers and packets are likely to hold what ffmpeg's never do.

The header is read whole within the limits. Frames are put together from the data packets in the file's
order; one that misses a part, or that the file cuts short, is left out. The index is read but names
a keyframe a second at most and no stream, so keyframes come from a walk of the whole file.

`pieria probe` gives what ffprobe does, with these choices:

- A codec is named by the code or tag AVI names it by, others by the code itself (`WMV2`, `0x0161`).
- A language is given as the file spells it (`en`), where ffprobe makes it `eng`.
- A stream's ID is its number in the file.
- The frame rate is the codec's own where the frames' times fit it, else the standard rate that fits the
  first 120 frames' times best. It's given as the average too where every frame comes one step after the last, also
  where ffprobe gives no average.
- A file cut short, or written to a pipe, has no duration, as by ffprobe.

`pieria keyframes` gives H.264's when they're shown, worked out as `avi-copy.md` says for AVI, the first one
as late as the stream's parameter sets say. Those of other codecs are given when they're decoded, which is a
frame or more early for MPEG-2, MPEG-4 Part 2 with B-frames and VC-1's Advanced profile. A keyframe is what
the file marks as one.

Audio is decoded for the jobs on sound (PCM, MPEG audio of every layer, AC-3, DTS and AAC) from the
stream's start, whatever time is asked for. Its first block is placed by its time, later ones by counting,
and every one's own time is told beside it. Copying, transcoding, stills and packet intervals from ASF are refused.

Why: Windows Media files are common in older libraries. The published specification's licence ended and
wouldn't suit this project's, so nothing was taken from it. Refusing what wasn't seen keeps a wrong guess from
giving wrong sound or times where another tool would be right. A crate of its own follows the repo's pattern
of one crate per container; it takes the two format structures and the picture order from `pieria-avi`, which
has them already.

Date: 2026-12-28
