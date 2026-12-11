### Added

- `pieria gpu-decode --subtitles FILE --subtitle-stream N`: FILE may be a Matroska or WebM file,
  whose subtitle stream N (by its place in `pieria probe`'s streams; the first subtitle stream
  by default) is burned in. Text tracks (ASS, SSA, SubRip, WebVTT) are drawn as a file of
  them is, with the fonts attached to the file offered after those of `--fonts`. Picture
  tracks (PGS, DVB, VobSub) are decoded as their times come, their frame scaled to fit the
  output with its shape kept, centred and on the bottom edge, and coded as the video is. Times
  count from the first video track's first picture, as the decoded stream's do.
- `pieria-subs`: `Picture::fitted` lays a picture subtitle on video of another size, and
  `durations` times Matroska blocks without a BlockDuration as RFC 9559 says.
