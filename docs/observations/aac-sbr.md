# HE-AAC's SBR data, as observed

How HE-AAC's spectral band replication (SBR) lays out its data and what the decoders do with
it, learned the way `aac-syntax.md` learned AAC's frames: from crafted frames decoded by two
independent decoders, starting from what `aac-setup-data.md` saw in encoders' files. SBR is
defined only by the paid ISO/IEC 14496-3, which wasn't read, nor any transcription of it or any
decoder's source. The model that wrote this had met descriptions of the layout in its training
and used them only to choose what to try. `aac-sbr-tables.md` records the code books measured
with this layout.

## The tools

- **Decoders:**
  - ffmpeg 9.0.2's own (`-c:a aac`), which gives 32-bit floats;
  - Apple's AudioToolbox through `afconvert`, which also gives 32-bit floats. ffmpeg's
    `aac_at` wrapper can't be used here: on HE-AAC it decodes the core alone, at half the rate,
    in 16 bits.

`crates/pieria-aac/src/tables/sbr_probe.py` builds the crafted frames: ADTS, a mono core of
1024 lines of 1 or -1 with pseudo-random signs below 6 kHz, then a fill element with the SBR
data, then the end element. Both decoders decode such a stream at twice the core rate, and give
two channels, the same in each, for a mono core. AudioToolbox's output leaves out about 1152
samples at the start that ffmpeg's has, read off where a loud frame's high band starts in each;
the measurements line each decoder's frames up accordingly.

## Where SBR data sits

`aac-setup-data.md` found SBR in the encoders' frames as a fill element (`aac-syntax.md`) whose
first 4 bits are 13, last before the end element. The crafted frames put it there: the rest of
the fill element's bytes are the SBR data, then zero bits to its end.

The decoders treat the bytes differently:

- **Left unread:** AudioToolbox ignores a frame's SBR data when the data ends a whole byte or
  more before the fill element does, and goes on with the last data it took. ffmpeg decodes it.
- **Read past the end:** ffmpeg drops SBR for that frame ("Expected to read 8 SBR bytes
  actually read 10") and gives the core alone, upsampled. AudioToolbox drops the frame's
  output.

So every crafted frame's data ends in the fill element's last byte.

## The header

A 1 bit says a header follows; the crafted streams send one in their first frame only, and
the frames after keep its settings. In order:

| Bits | Field | Observed |
|---|---|---|
| 1 | step size | 1: envelopes in 3 dB steps; 0: 1.5 dB steps |
| 4 | start | with the core rate, where SBR's bands start (below) |
| 4 | stop | with the core rate, where they stop |
| 3 | crossover | 0 in every crafted frame |
| 2 | | 0 in every crafted frame, not interpreted |
| 1 | first extra flag | when set, 5 more bits follow: frequency scale (2), alter scale (1), noise bands (2) |
| 1 | second extra flag | when set, 6 more bits follow: limiter bands (2), limiter gains (2), interpolation (1), smoothing (1) |

Each field was confirmed by what it changes in both decoders:

- **Noise bands** set how many noise floor bands there are, read through the inverse
  filtering bits (below). With start 8 and stop 8 at 24000 Hz: 0 and 1 gave one band, 2 gave
  three, and 3 gave four.
- **Limiter gains** 3 lets every band keep its envelope's level exactly: a last band 4 steps
  below the others reads as 4.00 steps in both decoders. 0, 1 and 2 pull it back up by
  different amounts, and a header without the second extra fields reads as limiter gains 2.

## A single channel's data

After the header, or the 0 bit saying there's none:

1. **1 bit**, 0 in every crafted frame (when set, more bits follow: `aac-sbr-syntax.md`).
2. **The time grid.** A 2-bit frame class. For class 0, the only one used here, 2 bits n give
   2^n envelopes, and 1 bit gives every envelope's frequency resolution: 0 for low, 1 for
   high.
3. **Delta directions:** 1 bit per envelope, then 1 bit per noise floor. 0 codes the values
   across frequency, 1 across time from the one before. The crafted frames, of two and four
   envelopes, have two noise floors; those of one envelope have one.
4. **Inverse filtering:** 2 bits per noise floor band.
5. **Envelopes,** in order. Across frequency: the first band's value as a raw number, 7 bits in
   1.5 dB steps or 6 bits in 3 dB steps, then one codeword per further band. Across time: one
   codeword per band. A frame of class 0 with a single envelope is in 1.5 dB steps even when
   the header says 3 dB: the noise floor probes use such frames, with a 7-bit raw value and
   `00` for each further band, and land.
6. **Noise floors,** in order. Across frequency: 5 raw bits, then one codeword per further
   noise band. Across time: one codeword per band.
7. **Sinusoids:** a flag; when set, one bit per high-resolution band, each adding a sinusoid
   in its band. The noise floor probes set two.
8. **Extended data:** a flag, 0 in every crafted frame.

What follows the extended data flag when it's set is for the change that decodes parametric
stereo; `aac-sbr-syntax.md` records the rest of the layout: channel pairs coded apart, a coupled
pair's noise floors, the header's defaults and the limits on envelopes.

### How the layout was confirmed

A raw value written after a run of all-zeros codewords lands where it was written only when
every field before it is as wide as recorded here. So these moves came out exactly in both
decoders, to within 0.3 of a step:

- the second of two envelopes started at its raw value with the counts of bands below;
- moving both raw values up 5 steps moved every band of SBR's range by 5 steps and nothing else;
- the same with the inverse filtering bits two per noise band, for one, three and four bands.

AudioToolbox's rule on unread bytes checks the rest: every crafted frame's data, sized as
recorded here, was taken.

## Time grids

Frame classes 1 to 3 were read in Apple's frames (below), with these fields after the class:

- **Class 1:** 2 bits, then a 2-bit count n, n 2-bit fields, a pointer, and one frequency
  resolution bit per envelope, n + 1 envelopes. The resolutions come from the last envelope
  back: read first to last, 5 of Apple's frames overran or ended short.
- **Class 2:** the same fields, the resolutions first envelope first.
- **Class 3:** 2 bits, 2 bits, two 2-bit counts n0 and n1, n0 + n1 2-bit fields, a pointer and
  a resolution bit for each of n0 + n1 + 1 envelopes.

The pointer is as wide as the bits needed to write the envelope count. What the 2-bit fields
and the pointer do to the envelopes' borders is for the change that decodes SBR.

## Apple's frames

`crates/pieria-aac/src/tables/sbr_syntax.py` makes mono HE-AAC ADTS files with Apple's encoder
through ffmpeg (`-c:a aac_at -profile:a 4`): sine, noise, chirp and click sources, at output
rates from 16000 to 96000 Hz but 64000, which it refuses, at 16, 32 and 64 kbit/s. It reads
each frame's SBR data with the layout here, the code books in `aac-sbr-tables.md`, and band
counts measured for each header it meets with the probes above. All 1,644 frames of the 96
files end in their fill element's last byte:

| Seen | Count |
|---|---|
| headers | 108 |
| frame classes 0, 1, 2, 3 | 1,221, 192, 186, 45 |
| envelopes across frequency, 1.5 dB and 3 dB steps | 921, 1,021 |
| envelopes across time, 1.5 dB and 3 dB steps | 27, 776 |
| frames with sinusoids | 186 |

Apple's encoder sends a header in the first frame and again later; no frame had extended
data.

## A coupled channel pair

A channel pair's SBR data starts with the same 1 bit, 0 here, then a coupling bit. With it set,
as in every probe:

1. one time grid, for both channels;
2. the delta directions of the first channel, then of the second;
3. one set of inverse filtering bits;
4. the first channel's envelopes and noise floors, as a single channel's;
5. the second channel's envelopes: each a balance, its raw value 5 bits in 3 dB steps or 6 in
   1.5 dB steps, then codewords from the balance books (`aac-sbr-tables.md`), `0` for each
   further band in the probes;
6. the second channel's noise floors, 5 raw bits each here;
7. each channel's sinusoid flag, then the extended data flag.

**Balance.** Both channels take their level from the first channel's envelope. A balance raw
value of 6 in 3 dB steps, or 12 in 1.5 dB steps, gives both channels the same level. Each step
up raises the left channel over the right by 6.02 dB in 3 dB steps and by 3.01 dB in 1.5 dB
steps, in both decoders within 0.1 dB, from 0 to 16 in 3 dB steps. AudioToolbox drops frames at
24 and above in 3 dB steps (72 dB apart); ffmpeg decodes them.

## Envelope values

- **Levels:** an envelope value raises its band's output by 3.0103 dB a step in 3 dB steps and
  by half that in 1.5 dB steps. Both decoders read every codeword in `aac-sbr-tables.md` as a
  whole number of steps, to within 0.3 of a step and mostly within 0.02.
- **Range:** ffmpeg drops SBR for a frame with a band below 0. AudioToolbox decodes such a band
  as 0. AudioToolbox drops a frame whose output peaks far above full scale, from about 35 steps
  of 3 dB on in these frames; ffmpeg doesn't.
- **Noise floors:** in a band holding a sinusoid, the sinusoid stands above the rest of the band
  by 3.01 dB more for each step the noise floor's value rises, from 11 to 30, in both decoders
  within 0.05 dB. Below about 11 the sinusoid sinks into the band and a step reads short.

## Frequency bands

With start 8, stop 8, crossover 0 and the default extra fields at a 24000 Hz core, SBR covers
the output's 64ths 16 to 40, each 375 Hz wide at 48000 Hz. Painting every other band 8 steps up
showed the edges, the same in both decoders:

- **High resolution:** 12 bands, edges 16, 17, 18, 19, 20, 22, 24, 26, 28, 30, 32, 36, 41.
- **Low resolution:** 6 bands, edges 16, 18, 20, 24, 28, 32, 41: every other high edge.

`sbr_measure.py` measures these after the books, and the noise band counts above.
