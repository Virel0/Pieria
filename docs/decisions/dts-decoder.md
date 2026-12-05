Decision: Pieria decodes the core of DTS Coherent Acoustics with its own code, written from
ETSI TS 102 114 v1.6.1 (clause 5, annex C's algorithms and annex D's tables), in `pieria-dts`:
the channel arrangements up to 3/2 (`AMODE` 0 to 9) with or without the LFE channel at either
interpolation factor, up to 16 subframes of up to four subsubframes, transient modes, every
Huffman code book of D.5 for bit allocation, transient modes, scale factors and subband samples,
the block codes of D.6, plain words up to `ABITS` 26, both scale factor tables, scale factor
adjustments, joint intensity coding, sum and difference coding (`SUMF`, `SUMS` and `AMODE` 3),
both 32-band filter banks and the LFE interpolation of D.8. Two tools are refused as
unsupported, frame by frame: ADPCM prediction (`PMODE` 1) and high-frequency vector
quantization (`VQSUB` below `SUBS`), because D.10 doesn't print their code books ("Due to its
extensive size, this table is not included here"), in v1.6.1 nor in the earlier versions
ETSI publishes. So are channel arrangements past 3/2, encoder revisions past 7 (table 5-16
says to mute them) and termination frames that end on a partial subsubframe.

A call decodes one core frame: its blocks of 32 samples per channel (512 in most streams) as a
planar `f32` `FloatBlock`, full scale at 1, ordered by location as the AC-3 decoder orders them
(left, centre, right, the surrounds, LFE last, as `pieria_headers::ac3::location` bits), with
the frame's `AMODE` and LFE flag, its header as `pieria_headers::dts` reads it, and its dialogue
normalisation, which isn't applied. An extension inside the core frame (XCH, X96, XXCH) and a
DTS-HD extension substream after it are stepped over, and the call takes the substream's bytes
too: the core is a whole mix of up to 5.1 of its own. Dynamic range coefficients are applied
only when the host asks, scaled in decibels as for AC-3. C.3.6 leaves the filter bank's output
scale open; it is 2^−15.5, where ffmpeg puts it, and the LFE channel's interpolated samples are
24-bit PCM, scaled by 2^−23. A frame decodes to the same samples on every run.

The core has CRC words, but 5.4.2 and 5.5.1 say the CRC test shall not be applied, so none is
tested. Every subframe's `DSYNC` word is checked, and every field against its table: an index
past a table, a Huffman code its book doesn't have, a block code past its levels, a joint
intensity source that isn't another channel, a channel count `AMODE` doesn't have, or subframes
that don't fill the frame, is an error the caller can skip. Everything a frame holds is bounded
by the format (16,384 bytes, five channels, 128 blocks), so no allocation depends on the input.

D.5 prints two books with flaws, transcribed as follows: table D129 gives the level of code 1581
(11 bits) as 37 twice, and the second is taken as −37, the one level otherwise missing; table
D65 has no rows for ±31 and ±32, so the four 15-bit codes left free decode to an error. Table
D.5.6's books for bit allocation code `ABITS` 1 to 12, as printed, so a Huffman-coded allocation
has no zero. Lossless quantization's step sizes (D.2.2) aren't used: 5.6 chooses them for `RATE`
31, which table 5-7 calls invalid.

Why: Melete's audio jobs (loudness, analysis, intro and credit detection) need films' DTS
decoded, and the core is what every DTS stream carries: DTS ES, 96/24 and DTS-HD streams carry
a core for decoders that don't know their extensions. ETSI TS 102 114 is free. Decoding ADPCM
or vector-quantized subbands without their code books would turn them into wrong audio, so
those frames are errors instead, and the code books would have to come from somewhere other
than the specification. Ordering channels by location as the AC-3 decoder does lets a host
treat both the same. Leaving dynamic range control off by default keeps the full range for
loudness jobs; the specification leaves it to the decoder, and ffmpeg's decoder never applies
it. The output scale and the reading of the two flawed books were checked against ffmpeg's
decoder as a black box (`docs/observations/dts-decoding.md`): on ffmpeg's encodes the two
decoders agree to within 2.3e-6, an SNR of 116 dB or more. Where ffmpeg's arithmetic strays from
the specification's numbers, the specification is followed: ffmpeg rounds scale factors
adjusted by `ADJ` down to whole numbers, and its perfect reconstruction filter bank differs from
the printed one by up to 2e-5, where this decoder's, built from D.8 as printed, gives a signal
back to within float rounding.

Date: 2026-12-05
