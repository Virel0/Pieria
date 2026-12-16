# DTS's core in fixed point, as ffmpeg 9.0.2 decodes it for lossless streams

A DTS-HD Master Audio channel coded over the lossy core is the residual left once the core,
decoded with integer arithmetic, was taken from the original. ETSI TS 102 114 gives the core in
real numbers only (clause 5 and annex C), so the arithmetic is recorded here as read from
ffmpeg 9.0.2's decoder run as a black box. No source of ffmpeg or any other DTS decoder was read.

## How it was measured

A core frame sent with a lossless frame whose residual is zero (written by
`crates/pieria-dts/tests/files/xll_writer.py`) comes out of ffmpeg as its integer core decode.
The core frames were crafted for each question by a writer of the core's syntax (clause 5): a
3/2 frame with no LFE channel, the non-perfect filter, block codes and plain words only, and one
subband, slot or code under test, the rest silent. Each stage was then solved for from the
output, a stage at a time from the filter bank inwards, and every reading checked against new
crafted frames before the next stage was taken on.

## The synthesis filter bank

| Stage | What ffmpeg's decoder does | Checked on |
|---|---|---|
| Window | D.8's non-perfect filter times √2 × 2^28, rounded to integers, except four taps one nearer zero (the window stays odd-symmetric; see below) | Every tap pinned by crafted single-slot frames |
| Window sums | C.3.6's two halves summed apart, each over 2^21, rounded half up: the slot's own half, plus the other half carried from the slot before; the output held to 24 bits | 128-slot runs of random subband samples; rounding the two halves together was wrong wherever two slots overlapped |
| Cosine modulation | C.3.6's split into a 16-point DCT-IV of the pair sums and a 16-point DCT-III of the crossed sums, then its scales 0.25 / (2cos((2k+1)π/128)) and −0.25 / (2sin((2k+1)π/128)) | 10,536 crafted slots, all exact |
| The 16-point DCT-IV | Split the same way again: an 8-point DCT-IV of the pair sums and an 8-point DCT-III of the crossed sums, each a direct sum over 2^23 rounded once, then 1 / (2cos((2k+1)π/64)) and −1 / (2sin((2k+1)π/64)) | As above; computing it through 1 / (2cos) of the whole gave 5,312 of the values wrong |
| The 16-point DCT-III | Lee's split: an 8-point DCT-III of the even samples, one of the odd ones summed in pairs, the latter times 1 / (2cos((2k+1)π/32)) | As above |
| Coefficients | Every scale rounded to 24 significant bits: over 2^23 below 1, 2^22 below 2, 2^21 below 4, 2^20 below 8; each product rounded half up. The cosines of the 8-point transforms over 2^23 | Fixed scales of 2^22 or 2^23 left 323 values wrong |
| Large slots | Where a slot's subband sample magnitudes sum past 2^22, each sample is taken over 4, rounded half up, and the result times 4: every output is then a multiple of 4. A sum of exactly 2^22 isn't scaled | 1,089 crafted slots of up to 32 large samples (553 of them past 2^22), and slots summing to 2^22 − 1, 2^22 and 2^22 + 1 |

The scaling held to the largest sums measured, about 4.3 × 2^22; past that, crafted slots
clip the output and can't be read. `pieria-dts` refuses a slot whose magnitudes sum past 2^24.

## Subband samples

| Stage | What ffmpeg's decoder does | Checked on |
|---|---|---|
| Dequantization | The quantizer step (D.2.1, over 2^22) times the scale factor (D.1), cut to its top 23 bits by dropping the bits below; the index times that, over 2^(22 − bits dropped), rounded half up | 1,264 crafted samples; rounding the full product was one off in 17 |
| ADPCM | The prediction's sum, the code book's coefficients (D.10.1, over 2^13) times the four samples before, over 2^13 rounded half up, added to the residual; the result held to 24 bits | 40 crafted frames of random code books and residuals over two frames each, the history carried |
| High-frequency vectors | Each element (D.10.2, over 2^4) times the scale factor, over 16, rounded half up | 40 crafted frames, one random vector and scale each |
| LFE samples | The scale factor times 0.035 kept to 1/16: the scale times 4,697,620 over 2^23, rounded half up; the code times that, over 16, rounded down; the result held to 24 bits | 78 crafted frames of steady LFE codes at every scale, and 210 single LFE samples; holding to 24 bits on 560 crafted frames of random codes at random scales, decimated samples up to 37 million before holding, 285,184 LFE samples, none different (without it, samples near frames whose decimated samples passed 2^23 differed); and 77 frames of steady codes, runs of 32 decimated samples from 9.2 to 37 million each, none different: held at 2^23 − 1, 22 of the filter's 64 phases come out below full scale, down to 8,387,386 as ffmpeg gives them, where clipping only the output differed in 8,456 samples |
| LFE interpolation by 64 | A 512-tap filter in integers over 2^23, symmetric, each output the sum of eight decimated samples times its taps, rounded half up once, held to 24 bits. Its taps aren't D.8's LFE filter scaled: they were measured (see below) | 12,288 samples of random LFE codes over three frames, the history carried |

## The measured tables

Two tables in `crates/pieria-dts/src/fixed/tables.rs` were measured from ffmpeg's output rather
than computed from the specification, as the code books D.10 leaves out were
(`docs/observations/dts-tables.md`).

**Four window taps.** `WINDOW` is D.8's non-perfect filter times √2 × 2^28, rounded to the nearest
integer, but for these four, which are one nearer zero:

| Tap | D.8 | D.8 × √2 × 2^28, rounded | In `WINDOW` | Output samples wrong with D.8's rounding |
|---|---|---|---|---|
| 235 | −0.01372423489 | −5,210,064 | −5,210,063 | 5 |
| 242 | −0.0159913823 | −6,070,730 | −6,070,729 | 16 |
| 269 | 0.0159913823 | 6,070,730 | 6,070,729 | 11 |
| 276 | 0.01372423489 | 5,210,064 | 5,210,063 | 9 |

The measurement: 40 crafted core frames, 16 slots each in all five channels, each channel with 1
to 32 subbands of random plain words (`ABITS` 8 to 14, scale factor indexes 40 to 75), went
through ffmpeg with a silent lossless frame over each, giving 102,400 samples of its integer core.
The fixed-point synthesis with `WINDOW` gives every one of them; with any one of the four taps at
D.8's rounding, the number of samples in the last column differ, and 41 with all four. The taps
were first found by fitting each output sample's window sum to crafted single-slot frames, which
left these four one off wherever they weighed in.

**The LFE filter.** `LFE64` was measured whole; D.8's filter for 64 times interpolation (`X64`)
isn't it at any scale. `X64` has no negative taps; `LFE64` has 178, down to −640,210 against a
peak of 6,290,049, and scaled to the same peak the two differ by up to half of it. Their sums
agree: each is about 64 × 2^23, the same gain. The measurement: single decimated LFE samples,
one in an otherwise silent stream (LFF 2), each code from −128 to 127 at scale factor indexes 40
to 112, 210 frames in all, went through ffmpeg with a silent lossless frame over each. Each of the
512 outputs a decimated sample gives is its value times one tap over 2^23, rounded, so each probe puts
every tap in an interval; the 202 probes whose decimated value is under 2^22 leave exactly one
integer in each tap's interval, once taps i and 511 − i, which the response shows equal, are
taken together. Those integers are `LFE64`. Probes with decimated values of 2^22 and more were
left out of the fit. The filter was then checked on
three frames of random LFE codes at random scales, the history carried from frame to frame:
12,288 samples, none different.

## At twice the core's rate

Lossless audio at 96 kHz over a 48 kHz core is coded as the residual over the core decoded at
96 kHz. It was measured the same way, on streams from `write_wide_probes` in
`crates/pieria-dts/src/decoder/tests/wide.rs`: the crate's core frames, with and without X96,
and a lossless frame at 96 kHz of zero residual after each.

| Question | What ffmpeg's decoder does | Observed on |
|---|---|---|
| Is X96's residual added? | No. The output is the core's 32 subbands in the lower half of the 64-band bank, the upper half silent (6.2.3's second way of making 96 kHz without X96), with X96 in the core frame, in the substream or absent | Probes of three frames with X96 coding subbands 0 to 40, in the core frame and in a substream: ffmpeg's output was within 1e-5 of the floating-point decode of the core alone through the 64-band bank, and 0.022 from the decode with X96. The fixed-point decode without X96 matched them and a probe without X96 exactly |
| Which rate the core takes | The lossless audio's: under lossless audio at 48 kHz, a core with X96 comes out at 48 kHz through the 32-band bank, X96 left out. A 44.1 kHz core under lossless audio at 88.2 kHz is refused ("Sample rate mismatch between core (44100 Hz) and XLL (88200 Hz)") and decoded as the core alone | A 48 kHz probe: every sample as `FixedDecoder`'s 48 kHz decode; an 88.2 kHz probe |
| The modulation | The 32-band bank's split carried one size up: a 32-point DCT-IV of the pair sums by the 16-point DCT-IV and DCT-III the 32-band bank uses, with 1/(2cos((2k + 1)π/128)) and −1/(2sin((2k + 1)π/128)); a 32-point DCT-III of the crossed sums by Lee's split into two of those 16-point DCT-IIIs, with 1/(2cos((2k + 1)π/64)); then 0.25/(√2 × 2cos((2k + 1)π/256)) and −0.25/(√2 × 2sin((2k + 1)π/256)), every scale rounded to 24 bits as the 32-band bank's are | 100 frames of single subband samples, a few a frame (`sparse`): 138 isolated samples gave each modulated sample to within ±0.15. With the outer scales 0.25/(2cos) and 0.25/(2sin), as in the 32-band bank, 23% of them fell in; with the 1/√2, all but 9 of 17,664, the intervals taken with D.9 times 2^30 as the window |
| The window | D.9's taps times 2^29, rounded, with the sums over 2^20, the two halves rounded apart as in the 32-band bank: the same as twice those taps over 2^21. D.9 times 2^30, rounded, gave 31 taps outside the intervals the isolated samples put them in, and left 172 output samples one off | The same 138 samples, every one of the 1,024 taps |
| Large slots | As in the 32-band bank: where a slot's subband sample magnitudes sum past 2^22, each sample is taken over 4, rounded, and the output times 4 | 1,700 frames of loud slots, 272,000 slots of which 12,249 sum past 2^22: with the threshold at 2^22 every sample matched; the largest sum not scaled was 4,194,258 and the smallest scaled 4,194,338, so a sum of exactly 2^22 wasn't seen. Two probes of 40 frames whose every slot sums past 2^22, up to 33.9 million, matched too with `pieria-dts`'s limit lifted |
| The LFE channel | Interpolated by 64 as at 48 kHz (`LFE64`), then by 2, each pair a quarter and three quarters of the way from the sample before to the sample, as the floating-point decode does it: the sample before plus a quarter of the difference, and the sample less it, the quarter rounded half away from zero | 60 frames of the LFE channel nearly alone: a least-squares fit of each output on the decimated samples gave `LFE64` spread by 2 and taken through [¼, ¾, ¾, ¼]; rounding the sums of a quarter and three quarters half up left 15,265 of 122,880 samples one off, every one a tie, rounded up where the sample rose and down where it fell |
| XCH, XXCH and XBR | Each channel set through a 64-band bank of its own; XBR's residuals added to the core's 32 subbands as at 48 kHz, X96 or not | Probes with XCH, XXCH in the core frame and in the substream, XBR over X96, and 7.1 as DTS-HD High Resolution carries it (XXCH, X96 for both sets and XBR for both): every sample |
| Damaged lossless audio | The frame comes out lossy at 96 kHz: X96's residual added in the core frame or the substream, through the same 64-band banks, so the next frame's first 960 samples differ from the fixed-point decode, which is the undamaged stream's, by up to 71,987 in 24 bits; from the frame after, every sample is the undamaged stream's again. Without X96 the frame also loses 32 samples, which every later frame keeps; at 48 kHz the next frame is the undamaged stream's. `pieria-dts` gives the next frame as the undamaged stream decodes it, the original samples | 60-frame 5.1 probes with a bit of frame 30's lossless header broken, X96 in the core frame, in a substream and none, and at 48 kHz (`dmg-*`) |
| A damaged substream header | ffmpeg's decoder doesn't check the header's CRC. Where a field it reads is broken, it decodes the frame lossy, and at 48 kHz the next frame's first 478 samples differ from the undamaged stream's (the two frames by up to 163,114 in 24 bits); with X96 in the substream at 96 kHz the stream also loses 32 samples. A broken CRC alone changes nothing. `pieria-dts` checks the CRC, loses the frame, and gives the next as the undamaged stream decodes it | The 48 kHz probe with each of the 192 bits from the header's sixth byte broken in turn: 84 changed frames 30 and 31 alone, 93 nothing, 15 more than that; the 96 kHz probes with one of the 84 |

Every probe gives ffmpeg's output with no sample different:

| Probe | Samples |
|---|---|
| X96 in the core frame, in a substream, and none; and lossless audio at 48 kHz over X96 | 107,520 |
| Single subband samples | 1,024,000 |
| Loud slots around 2^22 | 17,408,000 |
| The LFE channel, with the core and nearly alone | 1,228,800 |
| XCH, XXCH in the core frame and in a substream, XBR, and DTS-HD High Resolution's 7.1 | 442,368 |

No real stream examined carries lossless audio at 96 kHz.

## What wasn't measured

The perfect reconstruction filter, LFE interpolation by 128, joint intensity, sum and difference
coding, scale factor adjustments for Huffman codes, transients and the frame's dynamic range
weren't measured: no real lossless stream examined used the first five, and `pieria-dts`'s fixed
decoder refuses them, so lossless channels over such a core are refused. So are plain-word
subband samples past 24 bits, which no measurement reached, a slot summing to exactly 2^22 at
96 kHz, and X96 before any lossless audio has said the core's rate. Transients only choose
which scale factor a sample takes, and dynamic range isn't applied to the lossless path.

## The real tracks

With the core decoded this way and nothing handed in, `pieria-dts` gives ffmpeg's lossless
output bit for bit on every channel of 15 DTS-HD Master Audio test tracks posted for testing,
up to 120 seconds of each, from 4.0 at 16 bits to 7.1 and DTS:X beds at 24 bits, past the first
frame (which ffmpeg gives as the core alone) and short of the frames split across substreams,
which are refused. Every core frame of a 7.1 track was also compared, as the core alone, over
7,700 frames: none differed.
