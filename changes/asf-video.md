### Added

- `pieria transcode`, `gpu-decode`, `trickplay` and `black-frames` take the video of ASF files (`.wmv`,
  `.asf`): H.264, H.265, MPEG-1, MPEG-2, MPEG-4 Part 2, VC-1 (WMV 9), VP8, VP9 and AV1, each frame at the
  time ffmpeg's decoder shows it. `transcode` takes their PCM, MPEG audio, AC-3, DTS and AAC sound.
- `pieria remux` copies H.264 and H.265 with AAC, AC-3 or MP3 from ASF into HLS segments.
- A job that writes one whole file refuses an ASF file cut short, and one that writes segments says where
  the file ends.

### Changed

- `pieria keyframes` gives the time every ASF keyframe is shown at. It gave the time it's decoded at for
  codecs other than H.264.
