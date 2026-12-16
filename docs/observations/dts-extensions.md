# DTS core extensions, as ffmpeg 9.0.2 decodes them

ETSI TS 102 114 v1.6.1 clause 6 defines the extensions of the DTS core, XCH, XXCH, X96 and XBR,
and `pieria-dts` follows it. This records what the specification leaves open or gets wrong and
what ffmpeg 9.0.2's decoder was observed to do there, run as a black box. No source of ffmpeg or
any other DTS decoder was read.

## How it was observed

No free encoder writes these extensions (ffmpeg's `dca` encoder writes the core alone), so the
streams were written by the crate's frame writer (`src/decoder/tests/writer`), each to tell two
readings apart: a probe whose fields ffmpeg reads another way fails its `DSYNC` or sync checks,
or decodes to other samples. `write_probes` in `src/decoder/tests/extended.rs` writes them. Each
was decoded by ffmpeg and by `pieria-dts` and compared sample by sample, as `f32`. Two real
streams posted for testing were compared the same way, whole: a DTS ES 6.1 track with XCH in its
core frames (1,441 frames at 48 kHz), and a DTS-HD High Resolution 7.1 track at 96 kHz with XXCH
and X96 in its substream (1,523 frames, 1,559,552 samples a channel).

## XCH

| Question | What ffmpeg's decoder does | Observed on |
|---|---|---|
| Is the centre surround taken out of the surrounds? | Only where the core header's `PCMR` says the surrounds were mastered as DTS ES (table 5-17): with `ES` 0 the core's surrounds come out as they are | Two probes the same but for `PCMR`; the real track (`ES` 1) |
| By how much? | −3 dB: the surrounds less the centre surround times 0.70710637 measured, 1/√2 (0.70710678) to within the measurement; D.11's −3 dB, 23170/32768, is 1.4e-5 further | The ES probe, regressing each surround's difference on the centre surround over 8,192 samples |

## XXCH

| Question | What ffmpeg's decoder does | Observed on |
|---|---|---|
| The 6-bit downmix codes (`nDmixScaleFactor`, and `DownMixCoeffs` below their sign bit), whose meaning 6.5.3 leaves to D.11 without saying how | Code n is D.11's index 4(n − 1): 61 is 0 dB, 55 −3 dB, 49 −6 dB, half a decibel a code | Probes with scale codes 61, 55, 49, 40 and 11; the real track's codes (49 for both), whose 96 kHz output matches with this reading |
| The coefficient's seventh bit | A sign, set for positive, as C.9's 9-bit codes have it | A probe with code 55 and the bit clear |
| How the downmix is undone | Each channel the set's channels were mixed into less them times their coefficients (D.11's `DmixTable` over 2^15), then every channel before the set, LFE included, times the scale's inverse from D.11's `InvDmixTbl` over 2^16 | The probes; on the real track, every channel at a ratio of 1.000000 to ffmpeg's with the inverse table, and 0.999996 with the scale taken as 10^(dB/20) |
| Sets of more than two channels | Refused ("3 XXCH channels is not implemented"); the frame decodes to the core | A probe with a set of three |
| Joint intensity within a set (`JOINX`) | `JOINX` 1 in a set's second channel is read as the core reads it, but copies something other than the set's first channel: that channel's output differs by up to 0.029; `JOINX` 2 fails the `DSYNC` check | Two probes |

## XXCH layouts

Which layouts ffmpeg's decoder decodes was probed with 64 streams over a 5.1 core: 28 layouts and
2 with downmixes, each in the core frame and in a substream, and lossless audio over 4
(`write_layout_probes` in `src/decoder/tests/layouts.rs`). Where ffmpeg gave as many channels as `pieria-dts`, every
channel matched to within 9.2e-7; where it didn't, the frame is marked incomplete
(`docs/decisions/dts-extensions.md`).

| Layout | What ffmpeg's decoder does | Observed on |
|---|---|---|
| One set of one or two channels | Decodes it: Cs, Ch, Lsr, Lsr and Rsr, Lh and Rh, Lc and Rc each gave the core and the set, with and without an embedded downmix | 20 probes: within 9.2e-7 |
| More than one set | Refused ("2 XXCH channel sets is not implemented", and 3 and 4 likewise): the frame decodes to the core alone, its embedded downmixes not undone. Sets of one channel and of two, in any order, all give 5.1 | 20 probes of two to four sets, two with a downmix in the second set: ffmpeg's channels are `pieria-dts`'s times 0.7071, the −3 dB scale not undone |
| `nuCoreSpkrActivityMask` | Must be the core's speakers by `AMODE` and its LFE flag, each surround either as itself (Ls, Rs) or as the side one (Lss, Rss): 0x3F, 0x627 and 0x42F pass over a 5.1 core. Any other mask, wider, narrower, without LFE1 or with the surrounds as the rear pair, is reported as disagreeing with the core's, and the frame decodes to the core alone | 14 probes of 7 masks that disagree; the one-set probes for the 3 that pass |
| A set's side surround beside the core's surround on that side | ffmpeg names Ls and Lss alike as its side left channel: Lss in a set over a core that feeds Ls is left out, without a message, as Rss beside Rs; the set's other channels come through | 6 probes: Lss alone, Lss and Rss, and Lss with Rsr over a core naming Rss give 6, 6 and 7 channels where `pieria-dts` gives 7, 8 and 8 |
| Lossless audio over these | Over two sets or a disagreeing mask, ffmpeg's decode keeps the core's 5.1 and reports the lossless channels as referencing a core channel it doesn't have; over Lss and Rss beside Ls and Rs it gives 6 channels where `pieria-audio` gives 8; over one set of Lsr and Rsr it matches `pieria-audio`'s every sample | 4 probes |

ETSI TS 102 114 settles more than ffmpeg decodes: 6.5.1 allows up to four channel sets, 6.5.3
says each set's downmix goes into the core and the lower sets, to be undone once the set is
decoded, and 6.5.2 says an 8-channel decoder takes the core's speakers from
`nuCoreSpkrActivityMask` where it differs from `AMODE`; table 6-22 gives Ls and Lss as two
speakers, at −110 and −90 degrees. `pieria-dts` decodes these layouts so; what 6.5.2 doesn't say
is what a mask naming more or fewer channels than the core has means, and `pieria-dts` then keeps
`AMODE`'s speakers.

## X96

| Question | What ffmpeg's decoder does | Observed on |
|---|---|---|
| The 64-band filter bank, which 6.2.3 names and D.9 gives the taps of, but whose algorithm isn't given | C.3.6's algorithm with every size doubled: 32-point sums, cos((2i + 1)(2k + 1)π/128) and cos(i(2k + 1)π/64), the scales 0.25 / (2cos((2k + 1)π/256)) and −0.25 / (2sin((2k + 1)π/256)), and D.9's 1,024 taps as printed | Every probe and the real track |
| Its output scale | Twice the 32-band bank's, 2^−14.5: with the 32-band scale every channel came out at a ratio of 0.499998 | The real track |
| Its arithmetic | Nearer exact than `f32` gives in the cosine modulation: with it all in `f32` the real track strayed by up to 2.5e-5, with the modulation in `f32` and the filtering in `f64` by 2.2e-5; with the modulation in `f64`, by up to 1.5e-5, all of that on channels with joint intensity (see the next row). With the residual decoded as the next row says, the filtering in `f32` or `f64` gives the same largest differences to within 3e-8 | The real track |
| The residual's subband samples | Whole numbers, as the fixed-point core decodes them (`dts-fixed-core.md`): dequantized and vectors scaled with its rounding, ADPCM predicted with its, held to 24 bits. In real numbers the real track strayed by up to 1.5e-5 on channels with joint intensity; this way, by 3.96e-6 at most on every channel | The real track; the probes moved by under 4e-7 either way |
| `SEL96` with `HIGHRESFLAG96K` (table 6-4), whose loop for `ABITS96` 8 to 11 starts at n = 5 again, reading `ABITS96` 7's twice | n = 5 is read once; those for `ABITS96` 8 to 11 follow, four of them | Two probes, one each way: written as the table reads, ffmpeg fails its X96 `DSYNC` check |
| `JOINX96` in the second channel set, which the real track gives as 2 in a set of two | Names the set's first channel: read from 2, not 1. `JOINX96` 1 there fails ffmpeg's X96 `DSYNC` check | Two probes; the real track |
| Subbands with no bits (`ABITS96` 0) | Random samples, as 6.2.4.6 says: the output differs from zeros by up to 2e-3 and can't be matched | A probe |
| Revision 8 (`REVNO`), without `nSBS96` | Decoded, from subband 32 | A probe |
| The LFE channel at 96 kHz, which 6.2.4.7 interpolates by 2 with a 5-tap filter | Linear interpolation of the 48 kHz LFE channel: each pair of output samples a quarter and three quarters of the way from the sample before to the sample. On the real track each 96 kHz sample is that combination of two 48 kHz ones to within 2.2e-8 (least squares over 779,775 pairs; fitted over five samples, the other three take no weight), where the 5-tap filter differs by 4.7e-4 | The real track, against ffmpeg's own 48 kHz decode of its core (`-core_only`) |

## XBR

XBR's probes come from `write_xbr_probes` in `src/decoder/tests/rate.rs`, each over the same core
with and without the feature in question; ffmpeg's decode of each was compared with
`pieria-dts`'s and with ffmpeg's own decode of the core alone (`-core_only`), which differs by
0.01 to 0.02 on every channel but LFE, so each probe tells whether XBR was applied there.

| Question | What ffmpeg's decoder does | Observed on |
|---|---|---|
| Where the residuals go, which 6.3.8 gives as "prior to decoding" | Added to the core's subband samples after joint intensity has filled a channel's upper subbands, before sum and difference coding is undone; ADPCM prediction in the next frame takes the core's samples without them | Probes with joint intensity, with sum and difference on both pairs, and with ADPCM over four frames: within 1.4e-6 of ffmpeg's output each, where the residuals move the output by 0.01 to 0.02 |
| Subbands past a channel's active ones (`SUBS`) or vector-quantized ones | The residual is added there too, up to `naXBRActiveBands` | Probes with active subbands of 16 to 30 and with `VQSUB` of 20 to 28 |
| Channel sets past the first | Each adds to the next XCH or XXCH channel set's channels in turn, with that set's own `SHUFF` and transient modes | Probes with XCH and a set of one, and XXCH and a set of two, in the core frame and in the substream, with and without `nXBRTMODEFlag`; and probes whose XCH and XXCH sets have `SHUFF` 6 or 5 where the core's channels have 0 and 1 (`write_set_probes` in `src/decoder/tests/sets.rs`): within 1.25e-6 of ffmpeg's output, where the core's `SHUFF` would pick the other scale factor table |
| The header's CRC | Not checked: a frame whose XBR header CRC alone is broken decodes with its residuals. `pieria-dts` checks it, as 6.3.5 says, and takes such a frame as damaged, the core without them | A real 5.1 stream with the CRC broken in 1 frame in 100 (28 frames): ffmpeg's output didn't change, where `pieria-dts`'s moved by up to 3.5e-4; on a crafted stream with it broken in every frame, by up to 0.016 |
| Damaged XBR data | The residuals read before the damage are added, a subsubframe whose `DSYNC` word is broken included; the rest of that set and the sets after it aren't; a damaged header adds none | The same real stream with a field broken in the same 28 frames, which ffmpeg reports: its output moved by up to 3.5e-4 and stayed within 1.84e-6 of `pieria-dts`'s. Crafted 7.1 streams with XBR for the core and the XXCH set: the last `DSYNC` of the second set broken gives the undamaged output; of the first set, the core's residuals but not the rear pair's; every `DSYNC` of the second set broken, its first subframe's residuals only |
| XCH in the core frame beside XXCH in the substream | XCH is left out: the stream decodes to the core and XXCH's channels, its surrounds with the centre surround still in them, whether or not the asset's `nuCoreExtensionMask` names XCH; XBR's second set goes to the XXCH set | Crafted 7.1 streams with and without XBR, with and without the mask bit: 8 channels, within 2.1e-6 |

Not observed, and left to the host: sets coding more channels than the set in their place has.

XBR over X96, where 6.3.8 would have the residuals go to the 64-band samples, adds them to the
core's 32 subbands as without X96, before the X96 residual joins them under the 64-band bank's
lower half (`write_wide_probes` in `src/decoder/tests/wide.rs`): three probes, X96 in the core
frame and in a substream and a 7.1 stream with XXCH, X96 and XBR for both sets, came within
1.63e-6 of ffmpeg's output on every channel, where leaving the residuals out strays by 0.017.
Under lossless audio the residuals go the same way in fixed point (`dts-fixed-core.md`).

## Lossless audio over an extended core

No real stream examined carries lossless audio over a core with XCH, XXCH, X96 or XBR, so
ffmpeg's decoder was observed on streams the crate's frame writer makes with a lossless frame of
zero residual after each core frame (`crafted` in `src/decoder/tests/rate.rs`, and probes written
the same way): ffmpeg's decode of such a stream is its fixed-point decode of the core with its
extensions.

| Question | What ffmpeg's decoder does | Observed on |
|---|---|---|
| XCH's and XXCH's channels | Decoded in the fixed-point core's arithmetic (`dts-fixed-core.md`), each through a 32-band filter bank of its own: every sample as `FixedDecoder` gives it | 6.1 over XCH with `PCMR` saying DTS ES; 7.1 over XXCH in the core frame and in the substream |
| The downmixes embedded in the core's channels | Left in: the surrounds keep the centre surround at −3 dB, and XXCH's coefficients and scale aren't undone, before the lossless channels are added | The same streams: ffmpeg's output is the fixed-point decode with nothing undone, every sample |
| XBR's residuals | Added to the subband samples with table 6-16's integer arithmetic: the lossless step size times the scale factor, cut to its top 23 bits, times the index, rounded | 5.1 with XBR; 7.1 with XXCH and XBR for both sets |
| X96 | Left out: its residual isn't added, and the rate is the lossless audio's, the core through the 64-band bank in fixed point under lossless audio at 96 kHz (`dts-fixed-core.md`) | Probes with X96 in the core frame and in a substream, under lossless audio at 96 and 48 kHz |

## Damaged extension data

| Damage | What ffmpeg's decoder does | Observed on |
|---|---|---|
| One frame's XCH sync word broken | The frame keeps its seven channels: the centre surround silent, the surrounds as the core codes them, the centre surround still in them at −3 dB. Its filter bank is left as it was: running it on zeros instead strays by 1.1e-4 in the frame after | The real ES track, one frame broken: `pieria-dts` gives ffmpeg's output to within 3.1e-6 throughout |
| Every frame's XCH sync word broken | The stream comes out as the core alone, six channels; `pieria-dts` keeps the seven the core header promises, the centre surround silent, the other six within 3.1e-6 of ffmpeg's | The same track, every frame broken |
| One frame's XXCH header broken | The frame keeps its 7.1 at 96 kHz: the XXCH channels silent, the core as coded, its downmix and scale not undone; the second X96 set, for the silent channels, isn't decoded (decoding it strays by 2.5e-4 over the next three frames), and the XXCH channels' prediction history is kept (resetting it strays by 2.2e-2) | The real HRA track, one frame broken: within 4e-6 throughout |
| One frame's X96 header broken | 32 fewer samples in all, every later frame shifted | The real HRA track |

## Channel layouts

ffmpeg names a DTS stream's core surrounds as the side pair in every layout it gives: 5.1(side)
for a 5.1 core, 6.1 (FL FR FC LFE BC SL SR) for the DTS ES track, and FL FR FC LFE BC SL SR TC for
a DTS-HD Master Audio 6.1.1 test track with an overhead channel (`ffprobe`'s `channel_layout`).
For AAC's 6.1 (two test files, in MP4 and Matroska) it gives 6.1(back), FL FR FC LFE BL BR BC,
from the same speakers by name: so the order depends on the codec, not the speakers alone.

## Results

| Stream | Largest difference from ffmpeg's output |
|---|---|
| DTS ES 6.1 track, XCH | 3.1e-6 (Ls), 3e-7 to 2.7e-6 on the others |
| DTS-HD High Resolution 7.1 track at 96 kHz, XXCH and X96 | 3.96e-6 (Rss), 4.5e-7 to 3.5e-6 on the others |
| The four committed test streams (`ext-*`) | 1.3e-6 |
| DTS-HD High Resolution 5.1 track at 48 kHz, XBR (2,715 frames) | 2.0e-6 (Rs), 2.4e-7 to 1.96e-6 on the others |
| DTS-HD High Resolution 7.1 track at 48 kHz, XXCH and XBR in its substream (1,502 frames) | 3.65e-6 (Rss), 4.1e-7 to 3.34e-6 on the others |
| The two committed XBR test streams (`ext-xbr*`) | 1.1e-6 |
| The three committed streams of lossless audio over XBR, XCH and XXCH (`xll-ext-*`) | 0: every sample the same |

The core's own scale factor adjustments, which ffmpeg rounds (`dts-decoding.md`), weigh more
where an XXCH scale is undone: a probe with scale code 11 (−40 dB, undone times 100) strayed by
2.2e-4 on a channel with adjustments. Real streams embed scales near 0 dB (−3 and −6 dB here).
