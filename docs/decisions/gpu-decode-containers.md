Decision: `pieria gpu-decode` reads its video from Matroska, WebM, MP4 and QuickTime files as
well as from elementary streams. An input whose first bytes are EBML's magic number or an MP4
atom type (`ftyp`, `moov`, `mdat`, `free`, `wide`, `skip`, `pnot` after the size) is probed;
any other input is read as an elementary stream, as before.

- **Which stream:** `--video-stream N`, numbered as `pieria probe` lists streams, or the file's
  first video stream. The same option names the video stream of the Matroska file of
  `--subtitles` that an elementary stream came from, so one option serves both: where
  `--subtitles` names the input itself, the subtitles are timed from the stream decoded, its
  default included. With `--subtitles` naming another file, the option names the input's stream
  only, and that file's subtitles are timed from its own video, as for an elementary stream.
  `--video-stream` no longer needs `--subtitles`; on an elementary stream without them it's
  refused (status 4).
- **What the decoder gets** (`pieria_remux::Elementary`): H.264 and H.265 as NAL units, the
  configuration record's units first (`avcC`'s sequence and picture parameter sets; every array
  of `hvcC`, SEI units included), then each frame's units split at their lengths, parameter sets
  carried in frames kept. AV1 as temporal units: the `av1C` record's OBUs as a unit of their
  own, then each frame, which Matroska and MP4 store as a temporal unit without its delimiter
  (the AV1 Codec ISO Media File Format Binding and the Matroska codec mapping). A unit of
  configuration OBUs alone holds no frame, so an OBU there without a size field can't take in
  the frame after it. A missing or unreadable H.264 or H.265 record, a frame whose lengths run
  past its end, and video other than H.264, H.265 and AV1 are refused.
- **Dolby Vision:** the base layer is decoded alone as the plain HEVC (or H.264, or AV1) it is.
  HEVC units of the types Dolby gives its RPUs (62) and enhancement layer (63), unspecified in
  H.265's table 7-1, are left out, as `pieria remux --dolby-vision-81` leaves out the
  enhancement layer. A record of profile 5, or any record whose base layer has no compatibility
  ID (0) other than profile 7's, is refused (status 4): such a base layer isn't meant to be
  shown without Dolby Vision's processing.
- **Picture times** for burning subtitles in come from the file's timestamps, not the stream's
  frame rate: Matroska's block timestamps, MP4's presentation times before the edit list. The
  decoder puts pictures out in presentation order, so each picture takes the earliest
  presentation time among the frames read whose pictures haven't come out, less the first
  picture's: time zero is the first picture put out, as `burn-in-from-matroska.md` defines it
  for a track of the same file. Of HEVC, frames a decoder doesn't put out (RASL pictures of an
  IRAP picture that starts the stream, pictures before the first IRAP picture) are passed over by
  the same rule as the decoder's picture buffer (`pieria_headers::hevc::Skipping`). At most
  1,024 frames wait for their pictures; past that, the earliest is taken as one the decoder left
  out. `--subtitle-offset` is added to these times as to any. Times are kept only when
  subtitles are burned in.
- **Reading is streaming:** frames are read on a thread of their own, eight frames or 1 MiB a
  batch with two batches waiting (`pieria_core::pipeline::read_ahead`), each frame within
  `Limits`' allocation, as `pieria remux` reads them. Nothing reads the whole file.

Not covered: audio, starting part-way (`-ss`), HLS output, H.264 field pairs stored as one
field a frame (each frame is taken as one picture), and AVI files (read as elementary streams,
as before).

Why: Melete hands ffmpeg the media file, not an elementary stream, so taking a file is what lets
`gpu-decode` stand in for ffmpeg's decode. The remux path already reads frames from both
containers within `Limits`, so the elementary stream is built beside it rather than by a second
reader. Times from the file are what the file says the pictures are; a stream's VUI frame rate
may be missing, or wrong for variable frame rate video. Taking the earliest waiting time works
for any reordering a conforming decoder does, since it puts a picture out only once every
picture shown before it is out. Dolby Vision profile 8 and 7 base layers are HDR10, SDR or HLG
video on their own; profile 5's is coded in Dolby's own colour space and would come out with
wrong colours.

Date: 2026-12-11
