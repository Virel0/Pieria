### Changed

- Vorbis decodes in about an eighth less time on x86-64 processors with AVX2, level with ffmpeg
  on one thread, and HE-AAC in about a tenth less on every x86-64 processor: a packet's decode
  and the inverse MDCT the two share run compiled for AVX2 where the processor has it, with the
  same samples, bit for bit.
