### Added

- `pieria transcode` takes MPEG-2 video in 4:2:0 from Matroska and transport streams. It decodes it
  on the processor, and scales, tone-maps or burns subtitles into its pictures on the encoder's GPU
  where that is a Vulkan device.
- `pieria-mpeg2`'s `Decoder::set_tag` and `Picture::tag`: each frame carries the tag its bytes were
  pushed with.

### Fixed

- `pieria-mpeg2` drops the bytes of pictures already decoded when each push ends inside a picture. It
  kept them all, so a long stream stopped at the memory limit, and `pieria decode` took more memory
  than it needed.
