# DTS's missing code books, measured from ffmpeg 9.0.2

ETSI TS 102 114 describes two code books it doesn't print. D.10.1, for ADPCM prediction, has
4096 vectors of four coefficients, each entry the coefficient times 2^13 ("Due to its extensive
size, this table is not included here"); D.10.2, for high-frequency subbands, has 1024 vectors
of 32 elements, each element an 8-bit integer over 2^4. `pieria-dts` holds both as measured
here from ffmpeg 9.0.2's DTS decoder, run as a black box. `crates/pieria-dts/src/tables/measure.py`
does the measuring and writes `adpcm.rs` and `high_frequency.rs` beside it; it reads nothing but
ffmpeg's output and the crate's tables printed in the specification (D.1.2, D.2.1, D.8).

## Where else they were looked for

None of these prints either book:

- ETSI TS 102 114 v1.6.1 (2019), and v1.2.1 (2002), whose D.10.1 says "In the following
  table" and then has none.
- DTS's Coherent Acoustics patents on Google Patents: US 5,974,380, read through its
  description, and US 6,487,535 and WO 1997/021211, read in part, which share that
  description. They describe both books (4096 four-coefficient vectors searched as a tree with
  12-bit addresses; 1024 vectors of 32 samples, trained by the LBG method) and print numbered
  tables, none of them a code book, and mention no appendix. Search results for US 5,978,762
  and US 5,956,674, of the same family, showed the same description.
- The 1999 white paper "An Overview of the Coherent Acoustics Coding System": an overview, with
  the fourth-order predictor described but no coefficients.
- The 1996 AES convention paper 4293 on Coherent Acoustics is behind the AES library's paywall,
  so it isn't a free source either way.

A search for SMPTE, ATSC, DVB and DVD documents carrying DTS found none that holds them.
Decoders' sources weren't read.

## How

Each probe is a stream of crafted 3/2 core frames (five channels, 48 kHz, the non-perfect
filter bank, `HFLAG` 1) in which, per channel, one subband carries what is measured and every
other subband is silent; ffmpeg decodes it with `ffmpeg -f dts -i probe.dts -f f32le -`. Its
filter bank is the one D.8 prints, scaled by 2^−15.5 (`dts-decoding.md`): a float64 model of it
matches ffmpeg's output for a single subband sample to within 5e-8 at a peak of 0.13. Because
the filter bank is linear and the same in every slot, a subband's samples come back from the
PCM by least squares against that model's response, slot by slot. The samples come back within
about one unit of the scale the filter bank takes (where full scale is about 2^23), ffmpeg
holding them as integers.

**ADPCM, first pass.** Frames of sixteen subframes of one subsubframe; every other subframe,
each channel's subband 2 predicts with one vector (`PVQ`) from a single residual sample of
1000 at `ABITS` 16 and scale factor 100, after a silent subframe. Its eight samples are then the
vector's impulse response, and the four coefficients follow from them by least squares on
C.3.3's recursion. 40 vectors a frame, 103 frames.

**ADPCM, second pass.** Every subframe predicts, in subband 27, with vectors in a shuffled order,
from random residuals at `ABITS` 20 and scale factors 80 to 90, each subframe predicted from the
samples of the one before. A measurement whose samples come near ffmpeg's 24-bit limit is
dropped; the pass is repeated with new seeds until every vector has a measurement, and one
vector that always came near the limit (a resonant one) was measured again quietly, in
subband 13 at `ABITS` 12.

**High-frequency vectors.** Frames of four subframes of four subsubframes, with only the top
subband vector-quantized (`VQSUB` 30) and the vectors in order, scale factor 100; then again in
subband 11 (`VQSUB` 10, 13 active subbands) with the vectors shuffled and scale factors 80 to 95.
Each sample over its scale factor, times 16, is the element.

**Result.** All 4096 ADPCM vectors came out within 0.10 of an integer in 16,525 measurements,
the same integer in every pass, and all 1024 vectors of 32 elements within 0.0003 of an integer
in 2,080 measurements. The ADPCM entries run from −21,806 to 21,657 and the vector elements
from −87 to 89. The first ADPCM entry's first coefficient is 9928, the example D.10.1 gives, and
the first high-frequency vector is all zeros. The script writes the same files on every run.

In an exploratory run (not in the script) the high-frequency vectors were measured a third time
with every other subband of the eleven below carrying random samples and the two above other
random vectors, solved jointly: 1,040 measurements, all within 0.0003 of the same integers.

## How ffmpeg's decoder uses them

- A sample is its residual plus the prediction from the four reconstructed samples before it,
  as C.3.3 says, across subsubframe, subframe and, with `HFLAG` 1, frame boundaries. With `HFLAG`
  0 the samples before the frame count as zero. A subband with `PMODE` 1 and no bits
  (`ABITS` 0) is still predicted, from those samples alone.
- Prediction runs in every subband with `PMODE` 1, not only the lowest 20 that 5.5.1 allows a
  decoder to stop at.
- The samples it predicts from are those before sum and difference decoding.
- A vector's elements over 2^4 times the subband's scale factor are its samples, the first eight
  per subsubframe of the subframe; the step size isn't applied.
- ffmpeg clips every subband sample to 24 bits, −2^23 to 2^23 − 1 at that scale, predicted or
  not.
- ffmpeg also predicts a vector-quantized subband whose `PMODE` is 1. The specification's
  pseudo-code predicts only the subbands below `VQSUB`, and 5.1 describes vector quantization
  as being for subbands where prediction is off; `pieria-dts` follows the specification there.
