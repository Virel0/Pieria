### Added

- `pieria loudness FILE [STREAM]` prints an audio stream's integrated loudness, loudness range,
  true and sample peaks and ReplayGain 2.0 gain and peak as one line of JSON, and
  `pieria loudness --album FILE...` each track's and the album's, in place of Melete's ffmpeg
  `loudnorm` run for ReplayGain. Streams Pieria doesn't decode give status 4.
- `pieria-audio` decodes one audio stream of any file Pieria reads: FLAC, PCM, AC-3, E-AC-3 and
  DTS core, in their own files and in Matroska, MP4, QuickTime and transport streams, cut at
  the start and end as ffmpeg cuts them, with each channel's speaker.
- `pieria_loudness::measure_file` measures such a stream, weighing channels by their speakers.
- `pieria_ts::each_payload` hands out every PES packet of one stream.
- `pieria_mkv::Frame::discard_padding`, a block's DiscardPadding.
- `bench/benchmark.py` times the loudness job against Melete's ffmpeg run, and reports CPU time.
