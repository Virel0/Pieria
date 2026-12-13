# DTS-HD Master Audio's lossless extension in ffmpeg 9.0.2, as observed

ETSI TS 102 114 v1.6.1 clause 8 defines the lossless extension (XLL), and `pieria-dts` follows
it; this records the details the clause leaves open, read from ffmpeg 9.0.2's decoder run as a
black box, and how far the lossy core's fixed-point decoding was measured. No source of ffmpeg or
any other DTS decoder was read. No encoder of the format is free, so the streams were written
for the purpose by a writer of the crate's own (`crates/pieria-dts/tests/files/xll_writer.py`),
one stream per question, built so that each reading gives different samples; ffmpeg decoded
them to 32-bit PCM, which was compared with each reading and with `pieria-dts`'s decode. Real
streams were DTS-HD Master Audio test tracks posted for testing, which aren't in the repository.

## What clause 8 leaves open

| Question | ffmpeg's decoder |
|---|---|
| Adaptive prediction: 8.5.4's formula adds the prediction, its code takes it away | Takes it away: `s(n) = e(n) − ŝ(n)`, `ŝ` held to 24 bits. Adding gave 508 to 510 wrong samples of 512 in four streams, taking away none |
| Pairwise decorrelation's scale (`nQ`, `nRound`) | The coefficient over 8, rounded: `(α·b + 4) >> 3`. Shifts of 2, 4 and 5 were all wrong |
| Width of hybrid Rice's isolated sample positions (`nBits4SamplLoci`) | log2 of the segment's samples: 8 bits for 256, 7 for 128. 7 and 9 bits failed for 256 |
| A segment that reuses the parameters before it (`bUseSegStateCodeParm`) | It starts with part 1 again, with `ABIT0`, as the clause's code keeps `m_panSamplPart0` with the parameters. Reading no part 1 put 383 samples of 384 wrong |
| Where LSB parts are | After the MSB part of each channel set's segment, channel by channel in the original channel order, as the clause's text has it |
| Samples below the source's resolution | Stored with those bits empty: 20-bit samples come out shifted up by 4 in 24 bits |
| Samples beyond the storage width | Held to it at the end |
| A primary set's downmix matrix (`nLLDownmixType`) | A row per channel and no row of scales; with a row of scales the rest of the header read wrong |
| A hierarchical set's downmix matrix | A row per channel of the sets below: its scale code, then a coefficient code per channel of the set |
| Undoing the downmix | Each target loses `(s·U + 2^14) >> 15` per channel `s` of the set, `U = (inverse·coefficient + 2^15) >> 16` as C.9 gives it, each product rounded on its own; one sum rounded once was wrong in 249 samples of 1,024 |
| Is a target scaled back up by its inverse scale? | Not a target coded as original audio. A target coded over the core: its core samples are, `(core·inverse + 2^15) >> 16`, before the residual is added; scaling the core and residual together was wrong in 60,905 samples of 60,928 |
| A 16-bit stream over the 24-bit core | The scaled core is rounded to 16 bits, half up, then the residual added; the downmix products are taken at 16 bits |
| A target over the core with an LSB part | The core joins the MSB part: rounded, half up, to the MSB part's scale. Adding it after the LSB part was one off in about half the samples of the three frames of a 40-second DTS:X track whose targets had an LSB part |
| A negative scale code | ffmpeg's decoder drops the sign. C.9 gives it a sign, which `pieria-dts` keeps; no stream observed has one |

## Where the clause's own text disagrees with ffmpeg's decoder

`pieria-dts` reads these as ffmpeg's decoder does, since the readings below are what lets real
streams' frames and samples come out right:

- **The resolution shift (8.3.2, `nBitWidth`).** The field's description says decoded samples
  "shall be shifted to the right" by `nBitWidth − nBitResolution`. ffmpeg shifts them left, as
  8.6.1's last sentence has it ("shifted left by NumEmptyLSBs"): 20-bit samples in a 24-bit
  stream come out with four empty low bits, and shifting right gave every sample wrong.
- **A primary set's downmix matrix (8.3.2, `DownmixCoeffs`).** The description gives the matrix
  `nChSetLLChannel + 1` rows, "the extra row" holding scales, and for a primary set takes the
  rows from the primary group's channels. ffmpeg reads a primary set's matrix with one row per
  channel and no row of scales; with the extra row the rest of the sub-header read wrong and
  ffmpeg refused the stream ("Invalid XLL channel mask").
- **The navigation index (8.4.2's pseudo-code).** The listing reads a `SegmentSize[Band][Seg]`
  field of `nBits4SSize` bits before each segment's channel set sizes. There is no such field:
  in the real streams observed, the sizes add up to the frame's only without it. In the first
  frame of a 7.1 test track, the segments' sizes without it leave the 2 bytes that pad the
  frame to four; read with it, they claim 95 bytes where 6 remain.
- **Adaptive prediction (8.5.4)**, as in the table above: the formula adds the prediction, the
  code and ffmpeg take it away.

## Band CRCs and the end of the MSB part

None of the seven real test tracks carries band CRCs: `nBandDataCRCEn` is 0 in every frame that
passes its header CRC. So where they sit is read from table 8-2 and 8.4.4 alone: one ending each
channel set's MSB part in a segment, and from mode 2 one ending its LSB part, each over its own
part. ffmpeg's decoder doesn't check them: a stream written that way with one LSB byte flipped
decodes, to other samples, without an error. A mismatch is therefore taken as damage, the frame
stepped over like any other damaged frame, and never as a reason to refuse the stream. That
each channel set's MSB part ends, byte-aligned, exactly where its size says (8.5.2.2) held on
every frame of the seven tracks (18,013 frames in all, up to 40 seconds each).

## What ffmpeg's decoder refuses or does otherwise

- A channel set past the primary ones outside the hierarchy (`bHierChSet` clear), with or
  without a downmix: "No valid DCA sub-stream found".
- A downmix embedded into more than the primary sets, as in three-set hierarchies: its arithmetic
  for the middle set differed from every reading tried, so `pieria-dts` refuses these too.
- The first frame of a stream over a lossy core comes out as the core alone, in the streams
  written here and in a DTS:X test track; from the second frame on it's lossless. `pieria-dts`
  decodes the first frame losslessly too.

## The lossy core's fixed-point decoding

A channel coded over the core is lossless only if the core is decoded exactly as the encoder
decoded it when it took the residual. ffmpeg's lossless path decodes the core with integer
arithmetic of its own; clause 5 and annex C give the core in real numbers only. To see that
arithmetic, frames of a real core were sent with a lossless frame whose residual is zero, so
that ffmpeg's output is its integer core decode, and crafted core frames with one subband sample
each (1,536 of them, every band, four values, twelve scale factors) went through the same way:

- The synthesis filter bank's output is D.8's non-perfect filter applied to an integer vector of
  32 values a slot, at a scale of 2^7.5, rounded once: fitted that way, every output lies within
  0.57 of the prediction, and the fitted vectors lie within 0.13 of whole numbers.
- Those integer vectors differ from C.3.6's cosine modulation in real numbers by up to 7.9 (in
  the last of the 32, which C.3.6 scales by 5.09), and by up to 2.3 elsewhere, whatever the
  amplitude: the modulation rounds at several stages. Rounding C.3.6's two sums and its scaling,
  as written, gave 7,445 of 49,152 values wrong.
- How it rounds wasn't found, nor the arithmetic of dequantization, prediction and the LFE
  interpolation. Without them no channel over the core can be decoded exactly.

With that decode handed in (`pieria_dts::Core`), `pieria-dts` gives ffmpeg's output bit for bit
on every channel of these test tracks, 40 seconds each where the track is that long:

| Track | Samples per channel | Different |
|---|---|---|
| 4.0, 16 bits | 459,264 | 0 |
| 5.1, 24 bits | 1,920,512 | 0 |
| 7.1 (rear pair downmixed), 24 bits | 1,920,000 | 0 |
| 7.1 (wide pair downmixed), 16 bits | 791,040 | 0 |
| 6.1.1 (centre surround and overhead downmixed), 16 bits | 828,928 | 0 |
| DTS:X, 7.1 bed, 24 bits | 1,920,512 | 0 |
| DTS:X, 7.1 bed, 24 bits, up to its first frame split across substreams | 1,382,400 | 148 and 172 in two channels, all in the first frame, which ffmpeg gives as the core alone |

Two tracks carried lossless frames split across substreams by a peak bit rate buffer
(`nuExSSXLLSyncOffset` past 0), from about 2 and 29 seconds in; `pieria-dts` refuses those frames.
