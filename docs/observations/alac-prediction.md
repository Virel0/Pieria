# ALAC's predictor, observed

How a compressed element's residuals become samples, learned as `alac-frames.md` describes: from
the files of ffmpeg's and Apple's encoders, checked by decoding the 93 files to their encoders'
input sample for sample, and with crafted frames that ffmpeg's and Apple's decoders decode
(`crates/pieria-alac/tests/files/crafted.py`).

## The header

Each channel of a compressed element has a predictor header: mode (4 bits), shift (4), history
factor (3, `alac-entropy.md`), order (5), then as many coefficients, 16 bits each, two's
complement, the one for the newest sample first. The encoders write mode 0 and factor 4 always;
ffmpeg's orders 4 to 6 with shifts 4 to 9 at its default level, Apple's orders 4 and 8 with
shift 9. Apple's frame of silence carries order 4 with coefficients 1216, -928, -64 and 0 at
shift 9; ffmpeg's carries order 4 with 128, 0, 0 and 0 at shift 7, which predicts each sample as
the one before.

Crafted headers: a mode other than 0 is refused by Apple's decoder and ignored by ffmpeg's;
orders up to 30 decode alike in both; a shift of 0 is decoded by Apple's decoder (with no
rounding) and refused by ffmpeg's; shifts 1 to 15 decode alike.

## Prediction

With `x` the channel's samples and `e` its residuals, at order `n` and shift `s`:

- `x[0] = e[0]`, and up to sample `n`, `x[i] = e[i] + x[i - 1]`;
- from sample `n + 1` on, with `t = x[i - n - 1]`, the oldest sample before the `n` the filter
  reads: `x[i] = e[i] + t + ((Σ c[j] · (x[i - 1 - j] - t) + 2^(s - 1)) >> s)`, `c[0]` the
  newest sample's coefficient;
- each sample wraps to the bits the channel's samples take (`alac-frames.md`).

Then the coefficients move. Where `e[i]` isn't 0, from the oldest sample's coefficient
(`j = n - 1`) to the newest's, with `d = t - x[i - 1 - j]`: a positive error lowers `c[j]` by the
sign of `d` and loses `(|d| >> s) · (n - j)`, until it is 0 or below; a negative one raises
`c[j]` by the sign of `d` and loses `(-|d| >> s) · (n - j)`, until it is 0 or above. The rest of
the coefficients keep their values for the next sample.

The coefficients are 16-bit numbers in both decoders: a step past 32,767 wraps to −32,768, and
one past −32,768 to 32,767. No encoder observed writes coefficients near those ends, so the
files couldn't show it. Frames from Pieria's encoder did, where its coefficients started at
32,767 at shift 15 (16-bit stereo sines, and samples alternating between the two ends of their
range): ffmpeg's and Apple's decoders gave the samples the wrapped coefficients give and not
the others. A crafted frame whose four coefficients start at 32,767 and −32,768
(`coefficients-wrap-at-16-bits` in `crafted.py`) confirms it in both.

Order 31 is the exception: both decoders read its 31 coefficients and use none, every sample
from the second being `e[i] + x[i - 1]` (a crafted frame with 31 random coefficients). Order 0
leaves the residuals as they are.

The sum is 32-bit arithmetic that wraps: a crafted 24-bit pair (25-bit channels) with
coefficients of ±32,000 at shift 12, whose sums pass 32 bits on most samples, decodes in both
decoders as the wrapped sum gives and not as the exact one.
