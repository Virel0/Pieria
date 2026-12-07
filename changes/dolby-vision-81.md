### Added

- `pieria remux --dolby-vision-81` (and `pieria-remux`'s `Streams::dolby_vision_to_81` with
  `To81`) copies Dolby Vision profile 7 as profile 8.1: the base layer, each frame's RPU
  rewritten, the enhancement layer dropped, and a profile 8.1 record. Other profiles are copied
  as they are.
- `pieria-headers` reads and writes Dolby Vision RPUs (`dolby_vision::rpu`), from Dolby's
  published patents and observation, writes Dolby Vision configuration records, and puts
  emulation prevention bytes back into NAL unit payloads (`nal::emulation_prevented`).
