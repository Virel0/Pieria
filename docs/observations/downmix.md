# Channel fold-downs, as ffmpeg makes them

Melete folds surround sound down with ffmpeg in three ways: `-ac 2` when a track is converted to
stereo for a device (`music_convert.rs`), `-ac 1` and `-ac 6` where a job asks for one or six
channels (`segments`, `transcode/args.rs`), and its own stereo downmix for transcodes,
`aresample=ochl=stereo:clev=1:slev=0.707:lfe_mix_level=0.316:rematrix_maxval=1`
(`transcode/audio.rs`). What follows was learned from ffmpeg 9.0.2's output alone, as a black
box: each input channel in turn carrying a constant or every 16-bit value while the others were
silent, through each option, read back as floats, 16-bit and 32-bit integers; then random
samples on every channel at once, to see how the products are summed.

## The weights

For every layout ffmpeg names from mono to 7.1 (mono, stereo, 2.1, 3.0, 3.0 (back), 4.0, quad,
quad (side), 3.1, 5.0, 5.0 (side), 4.1, 5.1, 5.1 (side), 6.0, 6.0 (front), hexagonal, 6.1, 6.1
(back), 6.1 (front), 7.0, 7.0 (front), 7.1, 7.1 (wide), 7.1 (wide-side)), each output was the sum
of its inputs times these weights, `h` being √½, `c`, `s` and `l` the centre, surround and
low-frequency levels (by default `h`, `h` and 0):

| Input | Stereo | Mono | 5.1 |
|---|---|---|---|
| Front left, right | 1 to its side | `h` | 1 to its own |
| Front centre | `c` to each | 1 | 1 to the centre |
| Low-frequency | `l · h` to each | 0 | 1 to its own |
| Front left and right of centre | 1 to its side | `h` | 1 to the front left, right |
| Back left, right | `s` to its side | `s · h` | 1 to the back pair |
| Side left, right | `s` to its side | `s · h` | `h` to the back pair where there is one, else 1 |
| Back centre | `s · h` to each | `s · h` | `h` to each of the back pair |

With floats out, the weights stay as they are and a loud mix can pass full scale. With integers
out, or `rematrix_maxval=1`, every weight is divided by the largest sum of an output's weights,
where that is over 1: `-ac 2` of 5.1 into 16-bit samples gives the fronts 1 / 2.414 and the
centre and surrounds 0.707 / 2.414. Melete's downmix of 5.1 gives 0.34125 for the fronts and
centre, 0.24126 for the surrounds and 0.07625 for the low-frequency channel in each side: its
level of 0.316 split as `l · h`, 13 dB down.

## The arithmetic

- **16-bit samples to 16-bit samples:** each weight in 32768ths, rounded to the nearest; each
  output `(Σ x · w + 2^14) >> 15`, held within 16 bits. Over every 16-bit value on each channel of
  5.1, and 20,000 random frames on all at once, nothing else matched; the weights were the
  nearest 32768ths in every layout above but two: the centre's in 5.1 and 7.1 to stereo, 9,597
  and 7,424 where the nearest are 9,598 and 7,423. Melete's downmix of 5.1 and 7.1 into 16 bits
  had weights one or two 32768ths below the nearest, and not the same on the left and right
  (6,367 and 6,369 for the surrounds of 7.1).
- **Wider integers:** each sample and weight as a 32-bit float, the products added up, rounded
  to the nearest integer. Over 20,000 random frames, ffmpeg's results matched a fused
  multiply-add in one order of the channels on the machine observed, which another build's
  compiler needn't keep; Pieria rounds the sum of the same products.
- **Floats:** the same in floats.

## Streams that carry their own levels

AC-3 and E-AC-3 frames give the levels to fold them down with (ETSI TS 102 366's `cmixlev` and
`surmixlev`), and ffmpeg's decoder hands them on. ffmpeg then uses them
in place of its defaults and of the levels asked for: a 5.1 AC-3 stream whose frames say −4.5 dB
for the centre and −6 dB for the surrounds came out of `-ac 2` with weights 0.5946 and 0.5, and
out of Melete's downmix with 0.28387 and 0.23871 against 0.47742 for the fronts, its
low-frequency channel left out: the stream's levels, scaled down, not the ones Melete asks for.

## Folding into E-AC-3

ffmpeg's E-AC-3 encoder takes at most 5.1, and ffmpeg folds anything wider into 5.1 with the
side pair (5.0 (side) where the source has no low-frequency channel) before encoding: each input
channel of 7.1, 6.1, 6.1 (back), 7.1 (wide), 7.0 and hexagonal carrying a constant alone, through
`-c:a eac3`, decoded back. The front, centre and low-frequency channels went to their own; a
side pair to the sides at 1; a back pair to the sides at `h` where there was a side pair, else
at 1; a back centre to each side at `h`; the front pair beside the centre to the front pair at
1. Nothing was scaled down. `-af aresample=ochl=5.1(side)` before the encoder gave the same
bytes, so the reference files use it.

