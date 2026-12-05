# MP3's joint stereo, measured from two decoders

`src/tables/measure_stereo.py` measures these from ffmpeg 9.0.2's MP3 decoder (`-c:a mp3float`)
and Apple's AudioToolbox (`-c:a mp3_at`), black boxes, with crafted joint stereo frames whose
values are read back through the measured synthesis (`mp3-synthesis.md`), and writes
`stereo.rs`. The mode extension's bit 1 is mid/side, bit 0 intensity stereo.

## Mid/side

Mid alone gives left and right k times it, side alone k and -k: left = (mid + side) k, right =
(mid - side) k, with k within 5e-8 of 1/sqrt(2) in both decoders.

## Intensity stereo, MPEG-1

- The right channel's scale factors are positions. Position p of 0 to 6 (every band at once,
  `scalefac_compress` 13) gives left = mid × kl and right = mid × kr, the same in all 22 bands:
  0 and 1, 0.211325 and 0.788675, 0.366025 and 0.633975, 0.5 and 0.5, then mirrored, 1 and 0.
  These are within 1e-5 of kl = tan(p pi / 12) / (1 + tan(p pi / 12)), kr = 1 / (1 + tan(p pi /
  12)), which `stereo.rs` holds.
- Position 7 isn't intensity stereo: the band is left as it is, or mid/side with bit 1 set. It
  is so in 3- and 4-bit bands; position 3 in 2-bit bands is intensity stereo.
- It starts at the band after the right channel's last nonzero value: a value at line 1, 3, 5,
  13, 31, 37, 89, 135, 343, 417, 419 or 575 moves the start to the band after that line's (none
  for the last two). Bands below the start take mid/side if bit 1 is set.
- Band 21, which has no scale factor, takes band 20's position.
- Short blocks: each window starts on its own, after its own last value; band 12 takes band 11's
  position.

## Intensity stereo, MPEG-2 and 2.5

Positions read for every `scalefac_compress` value (the first of its longest scale factors
carrying the position): each value's lowest bit picks one of two families, and in both decoders
position p gives a ratio r = 2^(-k/4) (lowest bit 0) or 2^(-k/2) (bit 1), k = (p + 1) / 2
rounded down, on the left for odd p (left = mid r, right = mid) and on the right for even p,
within 4.8e-5. A scale factor of no bits is position 0: both channels get the mid.

Disputed, so not taken from both: AudioToolbox takes each length's largest position (1, 3, 7,
15, 31) as no intensity stereo and continues the ratios from 16 to 30; ffmpeg's applies the
ratio at 1, 3, 7 and 15 and takes 16 and up as no intensity stereo. Pieria follows ffmpeg.

Not measured: intensity stereo in mixed blocks; Pieria refuses it.
