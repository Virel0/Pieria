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
scale factor adjustments, subband samples past 24 bits, and slots whose subband sample magnitudes
sum past 2^24. Under lossless audio at 96 kHz a 48 kHz core comes out at 96 kHz, as ffmpeg's
decoder gives it: its 32 subbands in the lower half of X96's 64-band filter bank in fixed point,
measured the same way (the 32-band bank's split carried one size up, outer scales with a further
1/√2, D.9's window times 2^29, the same scaling of large slots, and the LFE channel interpolated
by 2 as in floating point, rounded half away from zero), X96's residual left out, as ffmpeg's
decoder leaves it out under lossless audio, whether X96 is there or not. The lossless audio's
rate decides: under lossless audio at 48 kHz the core stays at 48 kHz, X96 left out; no other
pair of rates is decoded at twice the core's, as ffmpeg's decoder refuses them; X96 before any
lossless audio has given the rate is refused, the rate not known, while a frame whose lossless
audio is missing or damaged later keeps the rate; and through the 64-band bank a slot whose
magnitudes sum to exactly 2^22 is refused, as whether it is scaled wasn't seen. Where a frame's
lossless audio is damaged and its core isn't, the frame is lost and the next comes out as the
undamaged stream decodes it, the original samples: the core frame is decoded in fixed point all
the same, so the filter banks carry on as undamaged. ffmpeg's decoder gives other samples there,
as it decodes the damaged frame lossy through the same banks (at 96 kHz, and at 48 kHz where a
field of the substream header is broken); for lossless audio the original samples are what is
right, so the next frame isn't held back to follow ffmpeg. The core's XCH, XXCH and XBR
extensions are decoded with it, as ffmpeg's decoder was observed to decode them under lossless
audio (`docs/observations/dts-extensions.md`): XCH's and XXCH's channels in the same arithmetic,
each through a filter bank of its own, with the downmixes the encoder embedded in the core's
channels left in, and XBR's residuals added with table 6-16's integer arithmetic, which the
specification gives; XCH in the core frame is left out beside XXCH in the substream, as in
`dts-extensions.md`; at 96 kHz each set has a 64-band bank of its own. Their channels follow the core's in speaker bit order, so lossless channels
over them join them by speaker. Damaged extension data are refused, not taken as damage, since
what ffmpeg's decoder joins lossless channels to in such a frame wasn't observed. A core this decoder refuses is left out, and lossless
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
lossy without saying so. Lossless audio over a core with XCH, XXCH or XBR is allowed by the
format, and ffmpeg decodes it; no real stream examined carries it, so the extensions were checked
on crafted streams whose lossless frames have zero residual, where ffmpeg's output is its own
fixed-point core: every sample the same. No real stream examined carries lossless audio at
96 kHz either; DTS-HD Master Audio allows it, and a host would otherwise fall back to ffmpeg for
every such track, so the 96 kHz core was measured on crafted streams the same way, every sample
of every probe the same (`docs/observations/dts-fixed-core.md`).

Date: 2026-12-16
