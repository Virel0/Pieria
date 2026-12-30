### Added

- `pieria transcode --api nvdec` decodes MPEG-2 (the Main and Simple profiles, 4:2:0) too.
- `pieria-nvenc`: `Mpeg2Decoder`, NVDEC's decoder for it.
- `pieria-mpeg2`: `jobs::Stream::checked`, which hands a GPU's decoder only whole pictures, with what
  damage hides made up.

### Changed

- `pieria transcode --encoder nvenc` without `--api`: MPEG-2 is decoded through NVDEC where its pictures can
  stay on the GPU, and on the processor as before where they can't or NVDEC doesn't take them.
