Decision: `pieria-dts` decodes the lossless extension of DTS-HD Master Audio (XLL) with its own
code, written from ETSI TS 102 114 v1.6.1 clause 8, a frame at a time to integer PCM at the
channels' storage width: the common header, channel set sub-headers and navigation index, each
checked by its CRC, and band data checked by theirs where `nBandDataCRCEn` says they're there
and by ending exactly where their size says; binary, Rice and hybrid Rice codes, with per-channel or common parameters
and segments that reuse the parameters before them; fixed and adaptive prediction; pairwise
channel decorrelation and the original channel order; MSB and LSB parts with authoring's width
reductions; samples below the source's resolution; channel sets of up to 16 channels each, 32
in all; and an embedded downmix of one hierarchical channel set into the primary sets, as
Blu-ray 7.1 streams carry their extra pair. It finds a frame in the first asset of a DTS-HD
extension substream, after a core frame or alone. Channels come out in the order of their
speaker bits (table 6-22), which are Pieria's speaker bits. Where the specification leaves a
detail open, ffmpeg's decoder was observed as a black box (`docs/observations/dts-lossless.md`):
how wide the positions of hybrid Rice's isolated samples are, that reused parameters keep part
1, the sign of adaptive prediction and the scale of pairwise decorrelation, how the downmix
matrix is laid out and rounded, that samples are stored with the bits below the resolution
empty and held to the storage width, and how a lossy core joins the channels coded over it.

Channels coded as the residual over the lossy core, which is how Blu-ray streams carry every
channel of their core, need the core decoded with the fixed-point arithmetic DTS's reference
decoder uses, so that core and residual add up to the original bit for bit. ETSI TS 102 114
gives the core only in real numbers (C.3), and the arithmetic wasn't identified from ffmpeg's
output (the observation records how far it got). So the decoder takes the core's integer samples
from its host (`Core`) and, without them, refuses such a frame; `pieria-audio` has none to give,
so it refuses these streams and the host falls back to ffmpeg, as before. Also refused: frequency
bands past the first (rates above 96 kHz), channel sets of different rates or widths,
replacement sets, channels that aren't speaker feeds, speakers placed by angle, channel sets
outside the hierarchy and parallel downmixes (ffmpeg's decoder refuses both), downmixes embedded
other than into the primary sets, widths above 24 bits, syntax versions past the first, and
lossless frames split across substreams by a peak bit rate buffer (found from the asset's sync
fields, or from a frame whose `nLLFrameSize` runs past the asset's lossless data). A frame is
refused only once the substream header's and the lossless headers' CRCs pass, and in a raw or
transport stream a refused frame ends the job, as in a container, rather than leave a gap. A negative downmix scale is
read with its sign, as C.9 gives it; ffmpeg's decoder drops the sign, and no stream observed has
one.

Why: DTS-HD Master Audio is one of the two lossless formats Blu-ray films carry, and lossless audio
must come out bit for bit as ffmpeg gives it, or a host can't use it in its place. Clause 8 is
free and nearly complete; the details it leaves open were settled by observing ffmpeg's decoder
on streams written for the test (no encoder of the format is free), each detail by a stream that
tells the readings apart. Refusing what can't be matched keeps a host's fallback to ffmpeg
honest: a core decoded in floating point and added to the residual would be lossy without
saying so. With ffmpeg's own integer core decode handed in, the decoder matches ffmpeg's output
bit for bit on every channel of seven Blu-ray-style test tracks (16 and 24 bits, 4.0 to 7.1,
DTS:X among them), which shows the rest is right; the core is the one missing piece. DTS:X
streams decode to the 7.1 bed their lossless channel sets carry, as ffmpeg's decoder gives them;
their objects aren't decoded.

Date: 2026-12-13
