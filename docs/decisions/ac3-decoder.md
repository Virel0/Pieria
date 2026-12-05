Decision: Pieria decodes AC-3 and E-AC-3 with its own code, written from ETSI TS 102 366 v1.4.1
and its annex E, in `pieria-ac3`. It takes every frame with a bit stream identification of 8 or
less, annex D's alternate header syntax included: every audio coding mode, dual mono and the LFE
channel, coupling with phase flags, rematrixing, all three exponent strategies and reuse, the
parametric bit allocation with delta bit allocation, every quantizer, grouped mantissas, and both
transform lengths. It takes E-AC-3 frames (11 to 16) of one, two, three and six blocks, at the
three sample rates and the three reduced ones `fscod2` gives (v1.2.1 of the specification;
v1.4.1 calls the code reserved), with the frame's exponent strategies, its defaults for the bit
allocation, SNR offsets and fast gains, every kind of metadata stepped over, the adaptive hybrid
transform (E.2.4: high-efficiency bit allocation, vector and gain-adaptive quantization, the DCT
across six blocks) for any channel, spectral extension (E.2.6: translation, noise blending, the
notch filter of its attenuation, scaling) and enhanced coupling (E.2.5). Enhanced coupling is
decoded as the annex defines it, from amplitudes alone: the fields it reserves for every coupled
channel but the first are stepped over. Bit stream identifications 9, 10 and past 16 are refused, as E.1.3.1.6 says
decoders mute them.

A call decodes one frame: an AC-3 frame, or E-AC-3's independent substream 0 (or the AC-3 frame
that stands for it) together with the dependent substreams after it, whose channels replace or
add to its own by their channel maps (E.2.8.2), so a 7.1 stream decodes as eight channels. The
substreams of other programmes that follow are stepped over; a stream that starts with one of
them, or with a dependent substream, is an error until substream 0 comes. A frame decodes to 256
samples per channel for each of its blocks (1536 for AC-3) as a planar `f32` `FloatBlock`, full
scale at 1, ordered by channel location as E-AC-3's channel map orders them (table E.1.4), LFE
last: for AC-3 and a single substream that is table 4.3's order. The frame gives the location
mask, the layout of substream 0 and its `dialnorm`. Dialogue normalisation isn't applied: 6.6
leaves it to the host's volume. Dynamic range control (`dynrng`) is applied by default, as
6.7.2.1 requires and ffmpeg's decoder does; the host can scale it from 0 (off) up, the gains
scaled in decibels, boosts by the whole factor and cuts by at most their full size, as ffmpeg
does (`docs/observations/ac3-decoding.md`). Heavy compression (`compr`) replaces it in the frames
that carry it when the host asks. In a programme with dependent substreams, the last one's gains
apply to every channel, as E.2.8.5 says, where ffmpeg applies each substream's own.

Zero-bit mantissas of channels whose `dithflag` is set get dither: uniform noise from −0.707 to
0.707 (6.3.4's optimum) scaled by their exponents, from a 32-bit linear congruential generator
started afresh in each frame from the frame's CRC words (AC-3's two; E-AC-3's one and the word
before it). The specification names no generator, so no decoder's noise matches another's; this
one makes a frame decode to the same samples every time, wherever decoding starts. The host can
turn dither off. The LFE channel has no `dithflag` and gets none. Bins without bits in a channel
coded with the adaptive hybrid transform follow the same rule, by block, where ffmpeg fills them
with noise whatever `dithflag` says. Spectral extension's noise (E.2.6.4.2.4), part of the
signal rather than dither, comes from the same generator, scaled to unit variance, whatever the
host says of dither. Transient pre-noise processing
(E.2.7) is read and not applied: it reworks the output after the transform with windows the
annex leaves to the decoder, so there is no one right result to match.

Every CRC of a frame and its substreams is checked before anything else is read: AC-3's two,
E-AC-3's one over the whole frame (E.2.2). A frame whose CRCs don't match, or that breaks the
rules of 6.10.2 (a block 0 that reuses what it can't have, coupling with fewer than two channels,
a bandwidth code past 60, a group or mantissa code past its quantizer, delta bit allocation past
the last band, unpacking past the frame's end), or E-AC-3's (a channel map naming more or fewer
channels than the substream codes, substreams of a programme with different numbers of blocks,
more than eight dependent substreams), is an error the caller can skip. Everything a frame holds
is bounded by the format: an AC-3 frame is at most 3840 bytes and an E-AC-3 frame 4096, a
programme at most nine substreams of six channels and 16 channels in all, and every array has a
fixed size, so no allocation depends on the input.

Frames may also be decoded on several threads (`threads.md`), with the same output, bit for bit,
as one. A frame's blocks start afresh and its dither starts from its own CRC words; only the
transform's overlap carries over, and it is the second half of the last block's transform alone.
So a worker decodes a run of 16 frames after decoding the frame before them, audio thrown away.
The calling thread finds the frames at each place it decodes, as one thread does, and takes a
worker's frame only where the worker decoded the same bytes right after a frame that the calling
thread's own last decode also decoded without an error; anything else, damaged frames and what
follows them included, it decodes itself, after bringing its own decoder up to date.

Why: Melete's audio jobs (loudness, analysis, intro and credit detection) need films' AC-3 and
E-AC-3 decoded, and the specification is free and AC-3's patents have expired. Floats in the
planar form of `docs/decisions/pcm-output.md` are what the transform produces and what analysis
takes. Decoding a programme's dependent substreams in the same call keeps a 7.1 stream one frame
of eight channels, as MP4 samples and Matroska blocks carry it, and ordering channels by location
keeps AC-3's order where nothing is added. Applying `dynrng` by default follows the specification
and matches ffmpeg, so jobs moved from ffmpeg measure the same audio; a loudness job that wants
the full range sets it to 0. Where the specification and ffmpeg part, on the gains of a programme
with dependent substreams, the specification is followed: it says "shall". A deterministic dither
keeps decoded audio repeatable, which tests and caches rely on; reseeding per frame keeps it so
after a seek. Checking CRCs costs little (frames are small) and keeps a damaged frame from
turning into loud garbage, where ffmpeg's decoder decodes it unless told to check. Against
ffmpeg, decoding the same stream with dither off on both sides gives the same audio within
1.4e-5 at unity gain (an SNR of 99.9 dB or more): ffmpeg holds each coefficient on a grid of
2^−23 before its transform, which this decoder doesn't. The reduced rates' hearing threshold is
the one of the rate each halves, which the specification leaves open and ffmpeg doesn't decode
(`docs/observations/eac3-decoding.md`). The vector tables are table E.3.1 to E.3.7 as printed,
where ffmpeg's decoder takes each vector of `hebap` 4 from the row after the one its index
names: the specification is the reference, and the two agree on everything else the transform
codes.

Date: 2026-12-05
