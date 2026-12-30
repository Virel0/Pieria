### Added

- VC-1 is decoded on the processor (`pieria-vc1`, written from SMPTE ST 421:2013): the Simple,
  Main and Advanced profiles' progressive pictures and the Advanced profile's interlaced frame
  pictures, with B pictures decoded on worker threads. `pieria gpu-decode --api cpu` takes it
  from an elementary stream, Matroska and ASF; `pieria trickplay` and `black-frames` from
  Matroska, ASF and transport streams.
- `pieria transcode` reads VC-1 from a transport stream.

### Changed

- `pieria gpu-decode --api auto` decodes VC-1 on the processor instead of refusing it, and
  `pieria transcode`'s `auto` sends the Simple and Main profiles there, and the Advanced
  profile wherever NVDEC isn't used. A stream with frames coded as two field pictures is
  refused (status 4) when the first comes.
