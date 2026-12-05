### Added

- `pieria_vorbis::ogg::each_block` decodes Vorbis from Ogg files, chained links included,
  trimmed by the granule positions, a batch of packets at a time on several threads.
- `pieria_flac::each_ogg_block` decodes FLAC from Ogg files, a batch of frames at a time on
  several threads, with the same checks and MD5 as native files.
- `pieria_vorbis::Decoder::decode_batch` decodes many packets at once on several threads.
- `pieria-audio`, and with it `pieria loudness`, decodes Vorbis in Ogg and Matroska and FLAC in
  Ogg.
