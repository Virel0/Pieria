### Added

- `pieria-vp8`: decodes VP8 on the processor, on one thread or several.
- `gpu-decode`, `transcode`, `trickplay` and `black-frames` take VP8 video from WebM, Matroska, MP4 and
  (`gpu-decode`) IVF, always on the processor. A WebM file's alpha layer is ignored.
- `probe` gives VP8's profile, bit depth, chroma format and size.
