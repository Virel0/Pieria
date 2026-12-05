# Opus in ffmpeg 9.0.2, as observed

RFC 6716 defines Opus completely, so `pieria-opus` follows it alone. What follows was learned by
running ffmpeg 9.0.2 as a black box on the files `crates/pieria-opus/tests/files/make.sh` makes
and on a five-minute encode made the same way, decoded with ffmpeg's `opus` decoder (its own)
and with `-c:a libopus`, both writing `-f f32le`.

- Both decoders drop the header's pre-skip and trim the padding at the end of the stream that the
  container records (Matroska's `DiscardPadding`, MP4's edit list), so their output is shorter
  than the packets' total by the pre-skip and that padding.
- The `libopus` decoder's float output sits on a 16-bit grid: every sample is a multiple of
  1/32768, so it differs from a float decode by up to about 2e-5. The `opus` decoder's output
  doesn't.
- The `libopus` encoder with `-application lowdelay` writes CELT frames only; `-cutoff 4000`
  makes them narrowband, and `-frame_duration 60` makes code 3 packets of three 20 ms frames.
- Both decoders give mapping family 1 in ffmpeg's channel order (front left, right, centre, LFE,
  then the rest), not Vorbis's order that the stream uses; the tests reorder theirs to compare.
- On the 5.1 MP4 of 10 ms frames, ffmpeg's two decoders differ from each other by up to 0.012
  (an SNR of 53 dB); Pieria's decode agrees with the `libopus` one to its 16-bit grid (86 dB),
  and with the `opus` one to 109 dB on the 20 ms 5.1 Matroska file.
- On SILK and hybrid frames, ffmpeg's two decoders part ways: the `opus` decoder's output differs
  from the `libopus` one by SNRs of 8 to 18 dB on the SILK test files, while Pieria's SILK output
  equals the `libopus` one sample for sample and its hybrid output agrees to the 16-bit grid.
  The tests compare with `libopus`.
- The `libopus` encoder's VoIP application writes SILK frames at low rates and hybrid frames
  above; `-cutoff 6000` and `-cutoff 8000` keep it to medium and wideband SILK, and stereo at
  40 kbit/s and up gives CELT frames.
