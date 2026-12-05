### Added

- `pieria-opus`, an Opus decoder written from RFC 6716 and RFC 8251: `Decoder` decodes packets,
  from a Matroska block or an MP4 sample, into planar `f32` blocks at 48 kHz, mono or stereo;
  CELT frames for now, with SILK and hybrid frames refused until SILK is added. `packet` splits
  packets into frames, in the normal and the self-delimiting form. RFC 8251's CELT test vectors
  pass in stereo and mono; `tests/vectors/fetch.sh` fetches them. `StreamDecoder` decodes a
  track as its header describes it: multistream packets mapped to up to 255 channels (mapping
  families 0, 1 and 255), with the pre-skip dropped and the output gain applied.
