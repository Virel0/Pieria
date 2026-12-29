### Added

- `pieria-ogg` reads Ogg files (RFC 3533): pages checked by their CRCs, packets put together
  across pages for any number of logical streams side by side or chained, damaged data skipped
  and counted, the codec of each stream told from its first packet, seeking by granule position
  and a stream's last granule position read from the end. Its `ogg_packets` example lists every
  packet.
- `pieria probe` describes Ogg files (`.ogg`, `.oga`, `.opus`): Vorbis, Opus and FLAC streams with
  their rates and channels, and the duration from the last granule positions, a chained file's
  links added up.
- The probe's audio details give Opus's pre-skip as `encoder_delay`, in every container.
- `pieria-headers` reads Vorbis's identification header.
- `pieria-bits` computes Ogg's page CRC.
