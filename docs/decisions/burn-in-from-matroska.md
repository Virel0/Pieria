Decision: `pieria gpu-decode --subtitles FILE` takes a Matroska or WebM file as well as a
subtitle file, and burns in its subtitle stream `--subtitle-stream N`, numbered as `pieria probe`
lists streams and `pieria subtitles FILE [STREAM]` takes them (by default the first subtitle
stream). The decoded stream (IN) is still an elementary stream; FILE is the file it came from.

- **Text tracks** (`S_TEXT/ASS`, `S_TEXT/SSA`, `S_TEXT/UTF8`, WebVTT) are read whole as
  `pieria-subs` reads them for `pieria subtitles`: the script from CodecPrivate, each ASS block
  holding its fields from ReadOrder on, its time the block's. They're drawn as a file of them
  is, with the same colour coding (`gpu-burn-in.md`).
- **Durations:** a block's BlockDuration; without one, the track's DefaultDuration; without
  that, the time to the next block in display order, as RFC 9559 says, taken as the next block
  that starts later, since blocks that start together show together. The last such block lasts
  to the end. A picture packet without either has no duration, so its picture lasts until the
  next, as the picture decoders already end it.
- **Picture tracks** (`S_HDMV/PGS`, `S_VOBSUB`, `S_DVBSUB`) are held as stored, at most four
  allocations of `Limits` of blocks, and decoded as the pictures' times reach them, so a long
  track is never held decoded; a packet the decoder refuses is passed over, as `pieria subtitles
  --pictures` passes it over. The picture showing is laid on the output as Melete lays picture
  subtitles today (ffmpeg's `scale` with `force_original_aspect_ratio=decrease`, then `overlay`
  at `(W-w)/2` and `H-h`): its frame scaled to fit inside the output with its shape kept,
  centred across and on the bottom edge (`pieria_subs::Picture::fitted`). Each rectangle is
  scaled as if with the transparent frame around it, colours multiplied by alpha, with
  Catmull-Rom's cubic (the picture shader's default), widened when shrinking; a frame of the
  output's size is copied as it is. Its bitmaps are drawn once while it shows. Their colours
  are coded in the output's own Y'CbCr (`YCbCr Matrix: None`), as ffmpeg's `overlay` codes
  them (`docs/observations/subtitle-burn-in.md`).
- **Times:** the first video track's first picture, the earliest timestamp among its first 16
  frames (the most H.264 and H.265 reorder), is time zero, as the decoded stream's first picture
  is; subtitles keep their places relative to it. A file without a video track keeps its own
  times.
- **Fonts:** the file's attachments that `pieria fonts` picks (by media type or name), read and
  kept when they start as a font file does, after `--fonts`' own and within the same bounds
  (1,000 fonts, four allocations of bytes, each within one): attachments past them are left
  out, so a file can't crowd out the fonts given, nor stop the job.
- **Bounds:** the blocks' bytes, each counted with the room its entry takes, within four
  allocations, and their number within the element limit. A picture's scaled rectangles, with
  the rows held between the two passes, take at most one allocation of the renderer's limits;
  past that the picture is refused, as the atlas refuses it.

Why: Melete burns in subtitles from the video file itself: text tracks drawn by ffmpeg's
`subtitles` filter, picture tracks laid over by its `overlay` filter. Reading the track from the
file saves extracting it first, and gives picture subtitles, which have no file of their own
here, a way in. Following Melete's placement and ffmpeg's colour coding keeps what viewers see
today. Timing from the video's first picture lines subtitles up with the pictures decoded from
that video's elementary stream, which start at its first picture whatever the file's first
timestamp. Decoding picture tracks as they show keeps memory to the packets, a few tens of
megabytes for a feature, rather than every picture decoded.

Date: 2026-12-11
