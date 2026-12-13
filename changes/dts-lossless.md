### Added

- Decoding DTS-HD Master Audio's lossless extension (XLL) to integer PCM, bit for bit as ffmpeg
  decodes it, in `pieria-dts` and through `pieria-audio`'s jobs. Audio coded over the lossy
  core, as Blu-ray streams carry it, is still refused: the core's fixed-point decoding isn't
  specified.
