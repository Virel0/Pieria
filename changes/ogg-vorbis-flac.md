### Added

- `pieria_vorbis::ogg::each_block` decodes Vorbis from Ogg files, chained links included,
  trimmed by the granule positions, its packets decoded on the threads the host allows.
- `pieria_flac::each_ogg_block` decodes FLAC from Ogg files, its frames decoded on the threads
  the host allows, with the same checks and MD5 as native files.
- `pieria-audio`, and with it `pieria loudness`, decodes Vorbis in Ogg and Matroska and FLAC in
  Ogg.
