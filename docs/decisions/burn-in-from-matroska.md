Decision: `pieria gpu-decode --subtitles FILE` takes a Matroska or WebM file as well as a
subtitle file, and burns in its subtitle stream `--subtitle-stream N`, numbered as `pieria probe`
lists streams and `pieria subtitles FILE [STREAM]` takes them (by default the first subtitle
stream of a codec Pieria burns in). The decoded stream (IN) is still an elementary stream;
FILE is the file it came from, and in a file with more than one video stream,
`--video-stream N` names the one IN came from; without it such a file is refused.

- **Text tracks** (`S_TEXT/ASS`, `S_TEXT/SSA`, `S_TEXT/UTF8`, WebVTT) are read whole as
  `pieria-subs` reads them for `pieria subtitles`: the script from CodecPrivate, each ASS block
  holding its fields from ReadOrder on, its time the block's. They're drawn as a file of them
  is, with the same colour coding (`gpu-burn-in.md`).
- **Durations:** a block's BlockDuration; without one, the track's DefaultDuration; without
  that, the time to the next block in display order, as RFC 9559 says (section 5.1.3.5.3). The
  RFC doesn't say what "next" is for blocks that start together; Pieria takes the next block
  that starts later, since blocks that start together show together. The last such block
  lasts to the segment's end, or where the file doesn't say, or says an end no later than the
  block's start (a Duration counted from a first timestamp past zero), to the end of time
  (`pieria_subs::durations`). `pieria subtitles` times text blocks by the same rule. A picture
  packet without either duration has none, so its picture lasts until the next, as the
  picture decoders already end it; `pieria subtitles --pictures` gives picture packets the
  track's DefaultDuration too.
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
- **Times:** the video track's first picture put out is time zero, as the decoded stream's
  first picture is: the earliest timestamp among the 16 frames (the most H.264 and H.265
  reorder) from the first one a decoder puts out. Of HEVC, the pictures before the first IRAP
  picture and the RASL pictures of one that starts a sequence aren't put out, as
  `pieria-headers`' decoded picture buffer decides (`hevc::Skipping`), so a stream cut mid-GOP
  is read on to its first IRAP picture, within 1,024 frames. H.264's decoder puts out every
  picture from the first, recovery point or not, so its first frames count as they come. A
  video track whose frames can't be read, or with no picture put out among its first 1,024
  frames, is refused. A file without a video track keeps its own times. Times of the pictures
  that go back (IVF's timestamps come from the file) are held at the latest so far, so a
  picture track is never decoded again from its start; the summary counts them
  (`subtitle_times_held`). `--subtitle-offset` adds to each picture's time on this timeline
  (`gpu-burn-in.md`): a stream cut from the file at picture P takes P less the first
  picture's time as its offset.
- **Fonts:** the file's attachments that `pieria fonts` picks (by media type or name), read and
  kept when they start as a font file does, after `--fonts`' own and within the same bounds
  (1,000 fonts, four allocations of bytes, each within one): attachments past them are left
  out, so a file can't crowd out the fonts given, nor stop the job. Those kept are searched
  first, before `--fonts`' own (`fallback-font.md`).
- **Bounds:** the blocks' bytes, each counted with the room its entry takes, within four
  allocations, and their number within the element limit. Laying a picture on the output
  takes frames of at most 65,535 pixels across and down (PGS and DVB code sizes in 16 bits,
  DVD in 12), at most 4,096 rectangles (as many bitmaps as the GPU's burn-in takes), and at
  most 66 weights for each pixel put out: the filter is widened 16 times at most, so a frame
  shrunk further skips source pixels rather than taking all of them. The second pass is fed in
  strips of 64 rows, so a picture's scaled rectangles, the weights of their columns and one
  strip's rows between the passes take at most one allocation of the renderer's limits: a
  Blu-ray's 1080p subtitles on a 4K picture fit. A picture that still doesn't is left out, the
  others burned in, and counted in the summary (`subtitle_pictures_skipped`).
- **Telling a Matroska file:** a file starting with EBML's magic number is read as Matroska
  whatever text follows, so a title near its start that reads as a SubRip timing line can't
  pass it off as a subtitle file.

Why: Melete burns in subtitles from the video file itself: text tracks drawn by ffmpeg's
`subtitles` filter, picture tracks laid over by its `overlay` filter. Reading the track from the
file saves extracting it first, and gives picture subtitles, which have no file of their own
here, a way in. Following Melete's placement and ffmpeg's colour coding keeps what viewers see
today. Timing from the video's first picture lines subtitles up with the pictures decoded from
that video's elementary stream, which start at its first picture whatever the file's first
timestamp, and counting only the pictures a decoder puts out keeps leading pictures it skips
from pulling subtitles early. Decoding picture tracks as they show keeps memory to the packets, a few tens of
megabytes for a feature, rather than every picture decoded.

Date: 2026-12-11
