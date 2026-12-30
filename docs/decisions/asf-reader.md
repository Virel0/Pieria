Decision: Pieria reads ASF files (`.wmv`, `.wma`, `.asf`), without writing them, with its own code in a
crate of its own, `pieria-asf`, written from observation alone: files ffmpeg wrote and ffprobe's answers about
them and about copies changed by hand or laid out again, recorded in `docs/observations/asf.md`. No specification
of ASF, transcription of one or other program's code was read.

What ffmpeg doesn't write is read where a rewritten copy of one of its files shows how ffprobe reads it: objects
of an unknown kind, passed over by their size; packets of every layout that chose its fields' widths; packets of
several sizes; several frames in one payload; and audio stored in rows. What that didn't show is refused as
unsupported, not guessed at: a stream of another kind than video or audio, one whose number has bits above
its low 7 set, and the layouts ffprobe refuses. A host then hands the file to another tool.

Encryption isn't recognised. No experiment showed how a file is marked as encrypted, and passing over unknown
objects passes over one that would say so. Such a file is refused only where something else in it is.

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

`pieria keyframes` gives the times keyframes are shown at (below). A keyframe is what the file marks as one.

Audio is decoded for the jobs on sound (PCM, MPEG audio of every layer, AC-3, DTS and AAC) from the
stream's start, whatever time is asked for. Its first block is placed by its time, later ones by counting,
and every one's own time is told beside it. `pieria packets` refuses ASF, though it lists AVI's.

Decided 2026-12-29: `gpu-decode`, `transcode`, `trickplay`, `black-frames` and copies into HLS segments take
ASF's video, in every codec Pieria decodes: H.264, HEVC, MPEG-1, MPEG-2, MPEG-4 Part 2, VC-1 (`WVC1` and
`WMV3`), VP8, VP9 and AV1.

- **Times.** ASF stores when a frame is decoded, in milliseconds. `pieria_asf::ShownOrder` works out when it's
  shown while the file is read, as ffmpeg's decoder does (`docs/observations/asf.md`): H.264 and HEVC from
  their picture order counts, MPEG-1, MPEG-2, MPEG-4 Part 2 and VC-1 from each picture's type, others when decoded.
  H.264 that doesn't say how many frames it reorders is judged by its first 64 frames.
  A frame is held until its time is known, 64 at most. Those past the last stored time go on at the stream's pace.
- **Packed MPEG-4 Part 2** is taken apart as from AVI. Where the empty frames that stood for the packed ones
  were left out, the frames get places spread evenly over the gap. ffmpeg gives two frames there one time,
  so one of them differs from Pieria's.
- **What a decoder is handed** is what it gets from Matroska. H.264 and HEVC come after 4-byte lengths, with their
  parameter sets from the setup data or the first keyframe. A VC-1 frame of the Advanced profile without
  a start code is given one.
- **Later segments and windows** start at the last keyframe shown by then. It's found from the index's entry two
  seconds earlier, or by walking the file where there is no index, so nothing lists every keyframe first.
- **Copies** go into MPEG-TS and fMP4 segments as from AVI: H.264 and HEVC, with AAC, AC-3 or MP3. Other video is
  refused there, and so are copies into Matroska or one MP4 file. Sound's times are counted in samples as Matroska's
  are, since milliseconds are too coarse.
- **A file cut short** is known by its data packets, which the header says end further on: it's treated as
  `files-cut-short.md` says.
- **Refused** as unsupported (status 4): WMV1, WMV2 and Microsoft's early MPEG-4 (`DIV3`, `MP43`), which have no public
  specification. Windows Media Audio can't be decoded or copied. Beside video Pieria takes, it only refuses a job
  that asks for the sound, as in AVI.
- A packet that doesn't read, as in a damaged file, ends a job with status 5.

Why: Windows Media files are common in older libraries. The published specification's licence ended and
wouldn't suit this project's, so nothing was taken from it. Refusing what wasn't shown keeps a wrong guess from
giving wrong sound or times where another tool would be right. Refusing all that ffmpeg doesn't write would have left out
files from other encoders, which ffprobe reads. A crate of its own follows the repo's pattern
of one crate per container; it takes the two format structures and the picture order from `pieria-avi`, which
has them already.

Why the video too: the pictures are the same streams Matroska and AVI hold, so only their times were missing. Working
those out as the file is read keeps memory to a few frames, and costs no pass before the job.

Date: 2026-12-28
