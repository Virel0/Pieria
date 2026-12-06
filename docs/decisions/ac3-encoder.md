Decision: Pieria encodes AC-3 and E-AC-3 with its own encoder in `pieria-ac3`, written from ETSI
TS 102 366 v1.4.1: the syntax of clause 4 and annex E, the decoder's processing of clause 6 run in
reverse, and the encoder guidance of clause 7. It takes planar `f32` blocks of any length, full
scale at 1, in the channel order of table 4.3 with LFE last (what the decoder gives), at 32, 44.1
or 48 kHz, in every audio coding mode but dual mono, with or without LFE: AC-3 at the bit rates of
table 4.13, E-AC-3 as independent substream 0 with six blocks a frame at any bit rate from 32
kbit/s up to what 2048-word frames hold. At 44.1 kHz frames alternate between two sizes, as table
4.13's do, so the stream keeps its bit rate. Samples past full scale are clipped and those that
aren't numbers taken as silence. The default bit rates are ffmpeg's: 96 kbit/s for mono, 192 for
stereo, 448 for 5.1. `dialnorm` is the host's, −31 dB by default; the other metadata fields say
"not indicated" or take their −3 dB defaults.

Each frame follows clause 7's steps:

- **Transient detection** (7.2.2): two biquads making a 4th-order Butterworth high-pass at 8
  kHz, the tree of one, two and four segments per block and the thresholds 0.1, 0.075 and 0.05,
  with the silence threshold; a block whose new samples rise switches to the two short
  transforms. In 2/0 mode both channels switch together, since rematrixing adds their
  coefficients. Dither is off in a switched block and the one after it (7.2.9).
- **Forward transform** (7.2.3), the KBD window of table 6.33 and the formula with its α, folded
  into a DCT-IV through the decoder's FFT; the decoder's inverse gives the samples back within
  1e-5.
- **Rematrixing** in 2/0 mode, per band and block, where the product of the powers of sum and
  difference is below four times that of left and right, below coupling when a frame couples.
- **Coupling** (7.2.4, 7.2.5, 6.4), decided for each frame and kept for its six blocks:
  - the channels: the most full-bandwidth channels that switch to short blocks in the same
    blocks, two or more, those that never switch winning a tie;
  - the range: from the lowest sub-band, down to sub-band 2 (5.7 kHz at 48 kHz), from which every
    band loses at most `1 − 1/√n` of each of the `n` channels' power over the frame, half what
    unrelated channels lose, up to the bandwidth (below) rounded up to a sub-band; none if not
    even the top band passes. The bands are table E.1.12's;
  - the coupling channel: the channels' average, each band's channels signed so they don't
    cancel, the right channel's sign sent as the phase flag in 2/0 mode (in other modes a band
    needing a sign fails the test above);
  - coordinates measured over the frame and sent once, in block 0, with the largest master that
    keeps every exponent at 0 or more and mantissas rounded to the nearest; leak codes 0 and 0;
  - the coupling channel's exponents planned as a channel's are, and its bits from the frame's
    one SNR offset.
- **Exponents** (7.2.7 to 7.2.10): a set sent for several blocks takes their smallest exponent
  in each bin; D25 and D45 share the smallest of two or four bins; differences are held to ±2 by
  lowering exponents only. The **strategy** of each channel is the cheapest way to cut the six
  blocks into runs, each run sending one set as D15, D25 or D45 in its first block, counting the
  set's bits and one bit for each step a block's exponent is lowered.
- **Bandwidth** by bit rate per full-bandwidth channel: 7 kHz below 32 kbit/s, then 9, 12, 15, 17
  and 18.5 kHz, and 20 kHz from 128 kbit/s; the LFE channel's seven bins. A coupled frame ends at
  the next sub-band edge, up to 11 bins higher.
- **Bit allocation** (7.2.12): the parametric model with E-AC-3's default parameters (decay codes
  2 and 1, slow gain 1, knee 2, floor 7, fast gain 4) for both kinds, and one SNR offset found by
  a binary search for the largest that fits the frame. When every offset is zero no mantissa has
  bits (6.2.2.1), and the encoder counts it so.
- **AC-3's limits on where blocks fall** (4.5): blocks 0 and 1 too long for the first 5/8 of the
  frame take a lower offset of their own; block 5's mantissas too long for the last 3/8 likewise;
  and a frame whose blocks end before 5/8 gets skip fields that move block 5's mantissas past it.
- **Quantization** (7.2.13): the symmetric quantizers rounded to the nearest level and grouped,
  the asymmetric ones rounded; `crc1` is solved so the first 5/8 checks to zero, and the reserved
  bit before `crc2` is set when `crc2` would read as a sync word.

A stream starts with 256 samples of silence, the transform's overlap (`PRIMING`), and `finish` pads
the end with silence until every sample given is in a frame. A frame is made from its own samples
alone, the transient filter starting afresh 64 samples before them, so frames can be made in any
order with the same bytes. With more than one thread, the encoder gathers eight frames' samples per
thread and makes them on all at once (`threads.md`). Enhanced coupling, spectral extension, the
adaptive hybrid transform, delta bit allocation and dynamic range words aren't written.

Why: Mneme converts TrueHD, DTS, Opus, MP3 and PCM to E-AC-3 5.1 for Apple's players, which
decode E-AC-3 but can't make it, and the specification is free. Clause 7 describes an encoder
that is "basic in operation" and leaves room; its choices are followed where they hold up and
replaced where they don't:

- Its rematrixing rule, read as "the largest of the four powers", would rematrix any two
  unrelated channels, whose sum is always the strongest; the coding-gain rule above raised the
  segmental SNR (256-sample segments) of a stereo music-like signal by 4 dB at 192 kbit/s.
- Coupling trades the waveform of the high bands for bits. ffmpeg's encoder couples every
  channel from a fixed frequency (`docs/observations/ac3-encoding.md`), which on the comparison's
  signals gained it 0.08 dB of SNR on average and cost 0.18 dB of noise-to-mask ratio: their
  channels share little, and coupling unrelated channels loses as much as it saves. Measuring
  what coupling would lose, frame by frame, couples only what it can rebuild. The values were
  measured on the comparison's 20 streams and on a signal whose channels share panned sources:
  allowing all that unrelated channels lose (`2(1 − 1/√n)`) lost the noise-to-mask lead on 4
  streams, 1.4 times the share chosen kept it by less, and 0.6 times gained less on the panned
  signal; beginning at sub-band 0 or 4 rather than 2, and leak codes of 2 or 4, changed the
  average SNR by under 0.05 dB; coordinates sent again in block 3, or whenever a block's own
  moved by 1 to 6 dB from those sent, gave 0.01 to 0.3 dB less; one band for the whole range
  made the tones 5 to 11 dB worse; ending at the sub-band edge below the bandwidth rather than
  above gave 0.16 dB less.
- Enhanced coupling (E.2.5) isn't written: ffmpeg's decoder refuses it
  (`docs/observations/eac3-decoding.md`).
- Block switching was kept although ffmpeg's encoder never switched on the test signals, and it
  costs SNR: it lowers the noise-to-mask ratio, which is what pre-echo raises.

Against ffmpeg 9.0.2's encoder at the same bit rates (stereo AC-3 at 192 and 256 kbit/s, 5.1 E-AC-3
at 384, 448 and 640 kbit/s; a music-like signal, noise bursts, tones and pink noise; both decoded by
ffmpeg), Pieria's streams have a lower noise-to-mask ratio (in 256-sample frames, against a mask
12 dB below each third-octave band's spread energy) in 19 of the 20 cases and the same in one, 0.97
dB lower on average, and an SNR 0.89 dB lower on average (1.20 before coupling), from 5.3 dB lower
to 1.9 dB higher. Coupling raised it on the music-like signal and the tones, by up to 1.7 dB; the
noise and the bursts, whose channels share nothing, don't couple. Where Pieria is still behind,
most of the error is in the frames where notes or tones start: Pieria codes them with short
blocks, and the frame's one SNR offset gives every block and channel fewer bits. Without block
switching the music-like signal's SNR rose 1.6 dB (stereo, 192 kbit/s) and 2.5 dB (5.1, 448) and
the tones' 5 dB (stereo, 256), the noise-to-mask ratio moving under 0.25 dB. On the panned signal,
coupling raised the SNR by 0.2 to 1.6 dB and lowered the noise-to-mask ratio by 0.3 to 1.8 dB:
ahead of ffmpeg on both in 5.1, behind it on SNR in stereo. The measures are in the pull requests
that added the encoder and coupling. Encoding 5.1 at 640 kbit/s on one thread took 0.97 s of
processor time for 5 minutes on an ARM64 machine, where ffmpeg took 1.55 s, but 1.46 s for 2
minutes on a low-power x86-64 one, where ffmpeg took 0.94 s; peak memory was 2 to 3 MB against
ffmpeg's 17 to 56 MB. Coupling changed the time of `pieria convert` by under 7 % either way.

Date: 2026-12-06
