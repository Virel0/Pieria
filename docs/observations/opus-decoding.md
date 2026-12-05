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
