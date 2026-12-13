Decision: Pieria encodes Opus with its own encoder, in `pieria-opus`, under the source rule of
`opus-decoder.md` extended to encoding: RFC 6716 (with RFC 8251) is the specification, and its
reference code, carried in appendix A, is normative and is followed where the prose leaves a
detail open, its encoder included. No other implementation is read: not libopus's repository
beyond what appendix A holds, not FFmpeg's Opus encoder, not opus-rs. Every table the bitstream
uses is the decoder's; the few constants the encoder's analysis takes from the reference (the
pitch search's table of fractions, the intensity bands by rate, the thresholds named below) come
under the same Simplified BSD notice (`crates/pieria-opus/LICENSE-RFC6716`).

The encoder takes 48 kHz mono or stereo, planar `f32` blocks of any length, full scale at 1, and
codes CELT-only packets of one 20 ms frame each: the table of contents (configuration 31,
fullband) and a frame of at most 1275 bytes. It codes at a variable bit rate around a target from
6 to 510 kbit/s, unconstrained, as ffmpeg's libopus encoder does by default; samples that aren't
numbers are taken as silence and those past twice full scale are clipped there. The decoded
stream runs 120 samples (`DELAY`, CELT's overlap) behind the input, and `finish` pads with
silence until every sample given has come out, so a container's pre-skip of 120 and an end trim
give back exactly the samples given.

The bitstream is the decoder's: the range encoder writes what `RangeDecoder` reads (RFC 6716,
5.1), and the allocation (4.3.3) is one function for both, the choices it codes on its way (which
bands are skipped, the intensity band, dual stereo) read by the decoder and made by the encoder
through one trait. Every packet ends the encoder and Pieria's decoder on the same final range; the
tests check each one.

What to code is decided as the reference's float encoder decides it (`celt_encode_with_ec`), on
the input at 16-bit scale after pre-emphasis by 1 − 0.85 z⁻¹:

- **Silence**: a frame that is all zeros after pre-emphasis is coded as silent, in 2 bytes.
- **Pre-filter** (4.3.7.1, the encoder's half): the frame and 1024 samples before it,
  downsampled by two and whitened by a fourth-order prediction filter, are searched for the best
  two lags at a quarter of the rate, refined at half, and the period checked at fractions of it
  from a half to a fifteenth, with continuity from the frame before. The gain, 0.7 of the
  normalized correlation, goes into 3 bits when it is above a threshold between 0.2 and 0.6 set
  by how far the period moved, the frame's size and the gain before; the tap set comes from the
  spreading decision's high-band average. The comb filter is run on the input, cross-faded from
  the frame before's over the window.
- **Transients**: the input high-passed by (1 − 2z⁻¹ + z⁻²) / (1 − z⁻¹ + z⁻²/2), its peak in each
  block of 60 samples. A block makes the frame transient (eight short transforms) when the run of
  blocks just before it scores 3, each under 0.15 of its peak counting 2 and each under 0.4
  counting 1, a louder one starting the count again; or when the last seven blocks after it are
  all under 0.15 of its peak.
- **Time-frequency resolution**: each band's L1 norm at every Haar step towards more time (or,
  in a transient frame, more frequency) resolution, biased towards fewer blocks, then a Viterbi
  pass with a switching cost from 3 to 12 by the frame's size; the selection bit is always 0.
- **Band energy**: the coarse energy is coded both against the frame before and without it, and
  the way whose values strayed less from those wanted is kept (the fewer bits on a tie); the
  fall a band's energy may make in one frame is bounded by the frame's size. Fine energy and the
  bits left at the end go as the decoder reads them, rounding to the nearest.
- **Spreading**: from the share of each band's values below a quarter, a sixteenth and a
  sixty-fourth of the band's mean energy, averaged over frames, with hysteresis from the frame
  before's decision; normal for transient frames. The reference resets the decision it compares
  against to normal every frame, which leaves its hysteresis without effect; Pieria keeps it, so
  a score near a threshold doesn't switch the spreading frame to frame.
- **Boosts**: a band whose log energy stands above its neighbours' (twice its own less theirs)
  by 12 or 24 dB gets one or two quanta more, in frames of more than 50 bytes.
- **Allocation trim**: from the channels' correlation over the first eight bands and the
  spectrum's tilt.
- **Band skipping**: a band is kept where it has more than 7/16 (9/16 above the bands coded in
  the frame before) of a bit per sample.
- **Stereo**: the channels are coded apart (dual stereo) when left and right look cheaper than
  mid and side by their L1 norms; intensity stereo starts at a band set by the rate, band 8 below
  35 kbit/s up to none above 130.
- **Rate**: each frame's size is the target's share less 40 bits per channel and 20 for the
  frame; 3/4 more for a transient frame or one whose bands want on the whole more than two steps
  of time resolution each, 1/2 more for more than one, 1/28 less otherwise; plus the bits already
  used, corrected by a drift that follows the average over about a thousand frames. Anti-collapse is on unless two frames before
  were transient too.
- **Shapes** (4.3.4): each part's nearest codeword of K pulses, by projection onto the pyramid
  when K is more than half the dimensions, then one pulse at a time where it most raises the
  correlation over the norm; the split angles from the parts' energies. The encoder doesn't
  rebuild what it codes, as the reference's doesn't, so folding and noise are the decoder's.

For speed, sums the reference takes one value at a time (the pitch search's correlations, the
pulse search's scores) are taken in eight lanes, and the split angle's arctangent is in single
precision: none of these is normative, and they move no result as far as the measures below show.

Not written, for later: SILK and hybrid modes, for speech at low rates; frames other than 20 ms;
constant and constrained bit rates; bandwidths below fullband, so even 6 kbit/s codes all 21
bands; more than two channels (multistream); rebuilding the bands in the encoder, which choosing
split angles by their distortion would need; the prediction of RFC 7845 (section 7) before the
first sample, which starts from silence instead.

Why: Melete's music conversion offers Opus at 160 kbit/s through ffmpeg's libopus, and Pieria
writes its own encoder for it. Decided 2026-12-12. The crates with encoders failed vetting
(`opus-decoder.md`). The reference encoder's analysis is a complete, published design
whose every step the RFC covers, so following it gave a working encoder without guessing at
another's; sharing the decoder's allocation and tables is what makes every frame decode exactly
as coded. Against ffmpeg 9.0.2 with libopus 1.6.1 at the same settings, on 18 signals at 96, 128
and 160 kbit/s, decoded by libopus, Pieria's noise-to-mask ratio was 4.4, 3.7 and 3.4 dB higher
(worse) on average, with 17, 16 and 14% fewer bits; at the rate libopus actually used, 2.5, 2.0
and 1.6 dB higher. At equal rate it was within 1 dB of libopus or better on 12 of the 13 music
and speech signals, better by 1.3 to 6.2 dB on three of them, and 1.4 to 2.0 dB worse on the
thirteenth, a recording; the rest of the gap is on the five signals of steady sine waves (4 to 13
dB), where libopus also spends up to twice the bits.
Converting 5 minutes of stereo FLAC took 1.3 to 1.6 s against ffmpeg's 2.3 to 2.5 s on an ARM64
desktop, and 3.5 to 4.5 s against 5.0 to 5.1 s on a low-power x86-64 machine, with 6 to 18 MiB
of memory against 17 to 56 (`docs/benchmarks/2026-12-13-opus-encode.md`).

Date: 2026-12-13
