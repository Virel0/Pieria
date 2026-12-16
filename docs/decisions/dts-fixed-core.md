Decision: `pieria-dts` decodes the DTS core a second way, in the fixed-point arithmetic ffmpeg's
decoder uses for lossless streams (`FixedDecoder`), and `pieria-audio` hands that core to the
lossless decoder, so DTS-HD Master Audio channels coded over the core, as Blu-ray streams carry
them, decode bit for bit with nothing handed in. ETSI TS 102 114 gives the core in real numbers
only, so the arithmetic was learned from ffmpeg's output as a black box, never its source, the way
the code books D.10 leaves out were (`docs/observations/dts-fixed-core.md`): the synthesis filter
bank's window, rounding and cosine modulation, with its scaling of large slots; dequantization;
ADPCM; high-frequency vectors; and the LFE channel's samples and interpolation by 64. The subframe
decoding is shared with the floating-point core, generic over the kind of sample. What wasn't
measured is refused, so that lossless audio over it is refused too rather than decoded nearly: the
perfect reconstruction filter, LFE interpolation by 128, joint intensity, sum and difference coding,
scale factor adjustments, core extensions (XCH, X96, XXCH, in the core frame or as XBR, XXCH or X96
in the substream's first asset), subband samples past 24 bits, and slots
whose subband sample magnitudes sum past 2^24. A core this decoder refuses is left out, and lossless
channels over it are refused, as are channels over a core of another length or without the channel;
a damaged core is damage. After a frame it missed, as one that failed or one the host says it lost,
the decoder decodes on to rebuild its filter banks, LFE interpolation and ADPCM history but holds
each frame back as damage until all of them are right again, so that one damaged frame leaves a gap
a few frames long rather than ending the job. A rebuild that lasts more than a second of frames, as
where ADPCM carries from frame to frame without a break, turns into a refusal, and the host falls
back to ffmpeg for the stream. `pieria-audio` says a frame was lost where it can tell: in a raw or
transport stream, where a core frame doesn't start where the one before it ended or lossless audio
comes without its core; in Matroska, where the timestamps jump by more than half a frame. A frame
cut cleanly out of a raw stream can't be told from the stream, and ffmpeg's decoder doesn't tell it
either. Two details of joining the core to the lossless channels were read from ffmpeg the same way:
a core's surround pair is under the lossless set's side surrounds where the set has those and no
surrounds, and the core, once scaled back up and rounded to the MSB part's scale, is kept to 24 bits
(`docs/observations/dts-lossless.md`).

Why: Every Blu-ray DTS-HD Master Audio track examined codes its core channels as the residual
over the core, so without the core's exact integer decode none of them could be decoded and the
host fell back to ffmpeg for all of them. The arithmetic is deterministic and was pinned stage by
stage on crafted frames that tell readings apart, then checked end to end: every channel of 15
test tracks, up to 120 seconds each, comes out as ffmpeg gives it, with no sample different.
Refusing what wasn't measured keeps that promise: an approximate core would make lossless audio
lossy without saying so.

Date: 2026-12-13
