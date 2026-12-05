# FLAC residual partitions as long as the predictor order, as observed

RFC 9639, 9.2.7 says a coded residual's partitions must each be longer than the predictor
order: the first partition holds the block's residuals after the warm-up samples, so it can't be
empty. ffmpeg's encoder writes empty first partitions anyway when asked for high predictor orders
and partition orders, and both reference decoders take them, so `pieria-flac` does too.

## Files observed

- **ffmpeg 9.0.2's FLAC encoder,** 16-bit stereo at 44.1 kHz, compression level 12 with
  `-lpc_type cholesky`, prediction order 32 and partition order 8 asked for
  (`crates/pieria-flac/tests/files/order-32.mkv`, made by that folder's `make.sh`; the same
  stream copied out to a FLAC file for libFLAC): its two 1024-sample frames use order 32 with
  partition order 5, 32 samples a partition, so each subframe's first partition is empty.
- **A stream made by hand** with that folder's `craft.py` (`escaped OUT WAV 3`, from a tenth of
  a second of 16-bit stereo tones): blocks of 1000 samples, then a last block of 3 coded with a
  fixed predictor of order 3 and partition order 0, so its only partition is empty and the whole
  block is warm-up samples.

## What the decoders did

| Stream | ffmpeg 9.0.2 | libFLAC 1.5.0 (`flac -t`) |
|---|---|---|
| Order 32, partitions of 32 | decodes; the audio matches STREAMINFO's MD5 | "ok" |
| Order 3, a block of 3 | decodes; the audio matches STREAMINFO's MD5 | stops at the last frame: "lost sync" after 4000 samples |

So both take an empty first partition after some warm-up samples, and `pieria-flac` does too.
A block of warm-up samples alone is taken by ffmpeg only; `pieria-flac` takes it as well, as it
decodes the same way, and no encoder seen writes it.
