### Changed

- `pieria transcode` keeps up to three pictures on the GPU at once where it scales, tone-maps or
  burns subtitles into pictures decoded on the processor or by NVDEC. MPEG-2 scaled from 1080 rows
  to 720 on a low-power machine takes a third of the time it did.
- It copies each picture once less on its way to a VA-API or NVENC encoder, and holds a segment
  in memory once while it writes it.

### Added

- `PictureProcessor::queue` and `finish` in `pieria-gpu`, and `encode_segment_from_buffers` in
  `pieria-vaapi`'s encoder.
