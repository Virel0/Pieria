Decision: `pieria-dts` decodes the extensions of the DTS core with its own code, written from
ETSI TS 102 114 v1.6.1 clause 6: XCH, the centre surround channel after the core's audio in its
frame (6.4); XXCH, up to four sets of channels beyond 5.1, in the core frame or a DTS-HD
substream's first asset (6.5); X96, residual subband samples in 64 bands that double the
core's rate, in the core frame or the substream, for the core's channels and XXCH's sets (6.2);
and XBR, residual subband samples in the substream that add resolution to the core's channels
and, set by set, to XCH's and XXCH's (6.3).
A frame decodes to the core's channels in the order they always took, then the extension's,
with each channel's speaker (`Frame::speakers`, table 6-22's bits); where an XXCH header names the
core's speakers, as 7.1 streams name side surrounds, the core's channels take them. The downmix
an encoder embedded in the channels before an extension's is undone: XCH's centre surround at
−3 dB out of the surrounds, where the core header says the surrounds were mastered as DTS ES
(`PCMR`, table 5-17), and XXCH's coefficients and scale as its set header gives them, read from
D.11's tables. An X96 frame comes out at twice the core's rate through the 64-band filter bank of
D.9, the LFE channel interpolated by 2. `pieria-audio` decodes DTS ES, DTS 96/24 and DTS-HD High
Resolution streams through it.

Where the specification leaves a detail open, ffmpeg's decoder was observed as a black box
(`docs/observations/dts-extensions.md`), and Pieria does as it does: the 6-bit codes of XXCH's
downmix (four of D.11's steps each, code 61 at 0 dB), its scale undone with D.11's inverse table;
the 64-band bank as C.3.6's algorithm taken to 64 bands, at twice the 32-band bank's output
scale; how the second X96 set numbers its joint intensity source; that the SEL96 fields of the
high-resolution quantizers follow those for `ABITS96` 7 rather than repeating them, as table
6-4's loops read; that X96's residual samples are dequantized and predicted in the fixed-point
core's arithmetic; and the LFE channel's interpolation by 2, which ffmpeg's decoder does
linearly, a quarter and three quarters of the way between samples, where 6.2.4.7 gives a 5-tap
filter; and where XBR's residuals go, which 6.3.8 puts "prior to decoding": into the subband
samples after joint intensity fills a channel's upper subbands and before sum and difference
coding is undone, past the channel's active subbands too, not into the history ADPCM predicts
from, each set after the first to the next XCH or XXCH set, with that set's own `SHUFF` and
transient modes; and that XCH in the core frame is left out where the substream has XXCH. A
frame with what this decoder
doesn't decode is decoded without it and marked incomplete (`Frame::complete`), so a host can
fall back to ffmpeg: LBR and lossless audio in the substream; XCH of more than one channel or
over a core without both surrounds; XXCH sets of more than two channels, and joint intensity
within an XXCH set; X96 subbands filled with random samples (`ABITS96` 0), joint intensity in
X96 sets past the second, and X96 revisions past 8; and XBR sets for channels the frame doesn't
have. Of these, three stay refused because ffmpeg's decoder gives nothing to match:
it doesn't implement XXCH sets of three channels, its joint intensity within a set copies a
source that wasn't learned, and noise subbands are random. The fixed-point core decodes XCH,
XXCH and XBR for lossless audio over them (`dts-fixed-core.md`) and leaves X96's residual out,
as ffmpeg's decoder does under lossless audio. XBR over X96 adds its residuals to the core's 32
subbands, under the 64-band bank's lower half, as without X96, as ffmpeg's decoder was observed
to, where 6.3.8 would put them in the 64-band samples. A frame whose extensions would feed one speaker twice, as where an XXCH header names
speakers for the core that one of its sets feeds, is decoded without its XCH and XXCH channels,
the core named by `AMODE`, and marked incomplete.

A frame whose XXCH layout ffmpeg's decoder doesn't decode is decoded as the specification reads
it and marked incomplete, so a host falls back to ffmpeg. ffmpeg's decoder decodes XXCH only
with one channel set, a header naming the core's own speakers by `AMODE` and LFE flag, either
surround as itself or as the side one (Lss, Rss), and no set speaker that it names as a core
channel's. So these frames are marked: more than one channel set; an XXCH header naming other speakers for the
core; and Lss or Rss in a set where the core feeds Ls or Rs, which ffmpeg's layouts name as the
same channel. The specification backs `pieria-dts`'s channels in the first and third, and where
the mask names as many channels as the core has: 6.5.1 allows four sets and 6.5.3 says how each
set's downmix into the channels below it is undone, 6.5.2 has an 8-channel decoder take the
core's speakers from `nuCoreSpkrActivityMask`, and table 6-22 gives Ls and Lss as two speakers.
It doesn't say what a mask naming more or fewer channels than the core's means, where
`pieria-dts` keeps `AMODE`'s speakers. In none of them can the output be checked against
ffmpeg's, which keeps the core alone or leaves channels out, so a host that would have had
ffmpeg's audio gets it. `FixedFrame::complete` says the same of the fixed-point core, and
`pieria-audio` refuses lossless audio over such a core.

Damaged extension data (a sync word not where the sizes say, a CRC that doesn't match, fields
past their tables, or data that run out) cost only the extension, not the frame. XBR stops where
its damage is found, as ffmpeg's decoder stops: the residuals read before it are added, the rest
of that set and the sets after it aren't, and the frame is marked damaged. XBR's header CRC is
checked although ffmpeg's decoder doesn't check it, so a frame whose XBR header alone is
damaged comes out as the core where ffmpeg's adds the residuals: 3.5e-4 apart on a real stream,
up to 0.016 on a crafted one. With damaged XCH, XXCH or X96 data the core comes
out as it was coded, its embedded downmix not undone, and the frame is marked damaged
(`Frame::damaged`) but not incomplete, since ffmpeg gives the same audio. The stream keeps its
channels and rate, so a host never sees them change: the extension channels of the last frame
that had them come out silent, their filter banks and prediction history left as they were
(XCH's centre surround where none came before, from the core header's `EXT_AUDIO_ID`); X96 data
damaged leave the frame at twice the core's rate, the core's subband samples alone through the
64-band bank, as 6.2.3 has a decoder do without X96 data, and an X96 set for XXCH channels left
silent isn't decoded. A damaged core frame is still an error the caller skips, as
`dts-decoder.md` says. `pieria-audio` hands such frames on and counts them for the host
(`Decoded::damaged`), as it steps over frames that don't decode at all.

`pieria pcm` writes a DTS stream's channels in ffmpeg's order for DTS, whose layouts name the
core's surrounds as the side pair: 6.1 as FL FR FC LFE BC SL SR, the centre surround before the
surrounds, where AAC's 6.1 keeps ffmpeg's "6.1(back)", the back pair first.

Dynamic range control, where the host asks for it, applies the same gain to every channel but
LFE, extension channels and 96 kHz frames included, after the downmixes are undone, so that the
undoing stays exact.

Why: DTS ES discs, DTS 96/24 music and DTS-HD High Resolution tracks carry their extra channels,
their high band and their extra resolution in these extensions; ffmpeg decodes them, so the core
alone was other audio and such streams were left to ffmpeg. Clause 6 is free. The undocumented details were each
settled by crafted streams that tell the readings apart, and the result checked on real streams:
a DTS ES 6.1 track and a DTS-HD High Resolution 7.1 track at 96 kHz decode to within 4e-6 of
ffmpeg's output on every channel, the core's own tolerance, and two DTS-HD High Resolution
tracks at 48 kHz with XBR, 5.1 and 7.1 with XXCH, to within 3.7e-6. Following ffmpeg's LFE
interpolation, where the specification prints another, keeps 96 kHz LFE within that tolerance
too; the two differ by half a sample at 96 kHz below 375 Hz, which no one hears. Damage handled
as ffmpeg handles it keeps the samples around a damaged frame as ffmpeg gives them, which losing
the frame wouldn't: a stream with one XCH sync word or XXCH header broken decodes to within 4e-6
of ffmpeg's output throughout. ffmpeg's decoder loses 32 samples of alignment for the rest of a
stream after damaged X96 data, which can't be followed; the core alone at 96 kHz is what the
specification gives. What ffmpeg's
decoder refuses or does at random can't be checked against it, so it is left to the host's
fallback, as the lossless decoder leaves what it can't match. Two XXCH sets of one channel gave
8 channels where ffmpeg gives 6, in frames marked complete, so a host never fell back; probes of
28 layouts found that ffmpeg decodes those listed above, each to within 9.2e-7 of `pieria-dts`,
and gives the core alone or fewer channels for the rest
(`docs/observations/dts-extensions.md`).

Date: 2026-12-16
