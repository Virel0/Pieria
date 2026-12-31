Decision: `pieria gpu-decode` reads its video from Matroska, WebM, MP4 and QuickTime files as
well as from elementary streams. An input whose first bytes are EBML's magic number or an MP4
atom type (`ftyp`, `moov`, `mdat`, `free`, `wide`, `skip`, `pnot` after the size) is probed;
any other input is read as an elementary stream, as before. Decided 2026-12-29: ASF files, by their first 16
bytes, are read too (`asf-reader.md`).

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
  the frame after it. Units of no bytes in a record are left out. Refused: a missing or
  unreadable H.264 or H.265 record, a frame whose lengths run past its end, video other than
  H.264, H.265, AV1 and VC-1 (VC-1 from Matroska only, laid out as `gpu-vc1-decode.md` says),
  an MP4 track with more than one sample description (its samples don't
  say which they're coded under), and Matroska video frames laced into one block (they'd share
  its timestamp).
- **Dolby Vision:** the base layer is decoded alone as the plain HEVC (or H.264, or AV1) it is.
  HEVC units of the types Dolby gives its RPUs (62) and enhancement layer (63), unspecified in
  H.265's table 7-1, are left out, as `pieria remux --dolby-vision-81` leaves out the
  enhancement layer. A record of profile 5, or any record whose base layer has no compatibility
  ID (0) other than profile 7's, is refused (status 4): such a base layer isn't meant to be
  shown without Dolby Vision's processing.
- **Picture times** for burning subtitles in come from the file's timestamps, not the stream's
  frame rate: Matroska's block timestamps, MP4's presentation times before the edit list. Edit
  lists, a leading empty edit included, are passed over: time zero is the first picture put out,
  as `burn-in-from-matroska.md` defines it for a track of the same file. Each frame read is
  numbered, and the decoder is told the number of the frame whose units it's given (`set_tag` on
  `pieria-gpu`'s stream readers and Vulkan Video decoders). A picture reports the number of the
  frame holding its first slice (for AV1, of the temporal unit that shows it) when put out
  (`Step::Output::tag`, `Overlays::tagged_bitmaps`), and takes that frame's presentation time,
  less the first picture's. A frame the decoder makes no picture of (one it can't read, a RASL
  picture it leaves out, a picture with `pic_output_flag` 0, pictures emptied from its buffer at
  a new sequence) leaves the other pictures' times as they are. A second picture from one frame
  is refused (status 4), as it would share the frame's time; so is a picture of a frame read
  more than 1,024 frames before the last. `--subtitle-offset` is added to these times as to any.
  Times are kept only when subtitles are burned in. H.264 stored a field per frame isn't timed:
  the GPU path refuses field pictures before any are decoded.
- **Reading is streaming:** frames are read on a thread of their own, eight frames or 1 MiB a
  batch with two batches waiting (`pieria_core::pipeline::read_ahead`), each frame within
  `Limits`' allocation, as `pieria remux` reads them. Nothing reads the whole file. A batch ends
  at the frame that takes it to 1 MiB, so it holds less than 1 MiB plus one frame; at most four
  are held at once (two waiting, one being filled, one being handed on), besides one frame being
  read and one frame's units copied out of the last: under 4 MiB plus six frames, about 390 MiB
  at the default 64 MiB a frame, and a few MiB for real video. The times held are 16 bytes a
  frame, for at most 1,024 frames.

Not covered: audio, starting part-way (`-ss`), HLS output, and AVI files (read as elementary
streams, as before).

Why: Melete hands ffmpeg the media file, not an elementary stream, so taking a file is what lets
`gpu-decode` stand in for ffmpeg's decode. The remux path already reads frames from both
containers within `Limits`, so the elementary stream is built beside it rather than by a second
reader. Times from the file are what the file says the pictures are; a stream's VUI frame rate
may be missing, or wrong for variable frame rate video. Tying each picture to the frame it came
from, rather than counting frames and pictures side by side, keeps every later time right when a
decoder makes no picture of a frame, for whatever reason the decoder has, without the reader
repeating the decoder's rules. Dolby Vision profile 8 and 7 base layers are HDR10, SDR or HLG
video on their own; profile 5's is coded in Dolby's own colour space and would come out with
wrong colours.

Date: 2026-12-11
