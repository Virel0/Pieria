Decision: `pieria-aac` encodes AAC LC with an encoder of its own. It takes planar `f32` blocks of
any length, full scale at 1, in mono, stereo, 3.0, 5.0, 5.1 or 7.1 (channel configurations 1, 2, 3,
5, 6 and 12, the channels in the order the frames code them), at any of AAC's 13 sample rates from 7350
to 96000 Hz; at a constant or an average bit rate, or by a quality from 0 (best) to 9; with long,
start, short and stop windows and mid/side stereo band by band. It hands out raw data blocks (MP4
samples, with the 2-byte AudioSpecificConfig Apple's encoder writes) or ADTS frames. Samples past
full scale are clipped and those that aren't numbers taken as silence. Without settings it codes at
the average bit rate ffmpeg's AAC encoder takes when given none: 69 kbit/s for a single channel,
128 for a pair and 16 for the low-frequency channel (128 for stereo), at most what the decoder's
buffer holds at low sample rates.

The syntax is the one `docs/observations/aac-syntax.md` records, and every table the frames use is
the decoder's measured one (`mp3-and-aac-sources.md`): code books, band edges, windows and the
synthesis, which the forward transform undoes as `docs/observations/aac-encoding.md` shows. No
encoder's or decoder's source was read; ffmpeg and AudioToolbox ran as black boxes. The rest is
this encoder's own:

- **Psychoacoustic model**: `pieria-mp3`'s encoder's (`mp3-encoder.md`) over AAC's bands: Bark
  spreading, tonality from spectral flatness, the threshold in quiet as the floor, masks scaled
  by lines per Bark (to a power under 1 at low bit rates, below). Its offsets below the spread energy are measured for AAC: 14 dB for a tone
  at every Bark (the MP3 model's 14.5 dB plus the band's Bark asked up to 38 dB of tonal bands
  high up), and for noise 3 dB from Bark 12 up, growing to 18 dB at Bark 0 (6 and 24 before). A
  short frame's band in a group may take as many times its quietest window's mask as the group
  has windows. The threshold in quiet stops rising at 12 kHz, at 21 dB SPL with full scale at
  96 dB SPL.
- **Window shape**: the Kaiser-Bessel-derived window in every frame. Against the sine window at
  the same average bit rates (64, 128 and 256 kbit/s), it lowered the noise-to-mask ratio by 11 to
  23 dB on tones and the band signal and by 6.2 dB on music at 256 kbit/s, raised it by 1.3 dB on
  music at 64, and changed it by 0.7 dB or less on the rest.
- **Bandwidth** by bit rate per channel, near ffmpeg's and AudioToolbox's at the same rates
  (`aac-encoding.md`): 11.5 kHz at 32 kbit/s a channel, 15.5 at 48, 17 at 64, 19.3 at 96 and the
  whole band from 128, never past 95% of the Nyquist frequency; the low-frequency channel to
  120 Hz. Lines above it are left out.
- **Window switching**: an attack is 128 samples (a short window's step) of the signal's first
  difference with ten times the energy of the most in the four runs before, in any of an
  element's channels, among the eight runs from sample 448 to 1600 of a frame's 2048. A frame with
  one, or between two that have one, is short, with start and stop frames around them; a pair's
  channels switch together and the low-frequency channel never does. A short frame's windows are
  grouped, a group starting at each attack and at the window after one.
- **Temporal noise shaping** in any long or short window whose lines from about 1.4 kHz up to
  the band the rate lets a filter reach predict each other well: a filter of order up to 12 (7
  in a short window) by the autocorrelation method, its reflection coefficients rounded to the
  4-bit table and run up the lines, kept where it leaves at most 35% of the lines' energy (4.6
  dB). The lines become what it leaves, each covered band's allowed noise scaled with its energy,
  so the decoder's filter shapes the noise in time like the signal, at the same ratio to each
  band's energy. Filters run up the lines, so the decoder, which stops them at max_sfb, filters
  the same lines from the same start; a filter starting at or above the frame's max_sfb filters
  nothing there and isn't written, so a frame whose bands all come out zero carries no filter
  bits. Mid and side are made from the filtered lines, as the decoder undoes mid/side before
  TNS.
- **Noise bands** (perceptual noise substitution): in a long window without a TNS filter, a band
  from 4 kHz up whose tonality is 0.3 or less is sent as its energy alone, book 13, where the
  frame's offset would code it with less than 6 dB between its energy and its noise. In a band
  coded as mid and side, both channels are noise or neither, each at its own channel's energy,
  as neither decoder applies mid/side to noise bands (`aac-decoding.md`).
- **Mid/side** band by band where the perceptual entropy of mid and side, (L + R) / 2 and
  (L - R) / 2, each allowed half the lesser of the two channels' noise, is at most 10% above that
  of left and right (and 0.01 bit, so equal channels flag every band); the mask field says none,
  all or each band. Intensity stereo isn't written.
- **Quantization**: each band's coarsest step whose noise stays under its mask is found first;
  one offset for the whole frame then moves every band's step, in quarters of a 1.5 dB step that
  each band rounds at its own place among four, faster for the higher bands when the offset is
  above the masks (half again as fast at the Nyquist frequency as at the bottom). Each value
  rounds to the level whose reconstruction is nearest. A band whose energy is under what it may
  take is left at zero; scale factors are kept within 60 of each other by making the finer of two
  far-apart bands coarser.
- **Noiseless coding**: each group's books and sections are searched together for the fewest
  bits, over the smallest pair of books that holds each band and the pair after it, a band of
  zeros taking book 0 or the zero codewords of its neighbours' book.
- **Rate control**: the decoder's buffer holds 6144 bits a channel. A frame is given the bit
  rate's share times its perceptual entropy against the average so far (to the power 0.3, from
  half to twice), plus a tenth of how far the buffer is above 30% of the room it has for saved
  bits (less where below), from what earlier frames left in the buffer, spending what the buffer
  can't keep, in whole bytes, as frames are written, so a frame that fits never takes the buffer
  below empty; the frame's offset is the lowest whose bits fit. A constant bit rate pads with
  fill elements where the buffer would overflow, carrying the bits short of a byte to the next
  frame's padding and padding them in the last frame where the buffer can give the rest of a
  byte, so the stream holds the bit rate to the byte; an average one doesn't pad, and once the
  stream's end is known shares what the buffer saved out over the frames left. A quality
  codes at offset 2q - 4 (quality 2 at the masks) within the buffer.
- **Batches and threads**: as `pieria-mp3`'s encoder, frames go in batches of 16 whose analysis
  and searches depend on each frame's own samples and whose budgets are planned in order from the
  buffer the batch starts with, so a batch makes the same bytes on any number of threads
  (`threads.md`).

The decoded stream runs 1024 samples behind the input (`DELAY`), and `finish` pads with silence
until every sample given has come out. Not written: intensity stereo, pulses, the
sine window, configurations 4 and 7 and program configurations, HE-AAC, and CRCs.

Why: Melete converts music, trailers and lossy streams to AAC with ffmpeg's encoder, and Pieria
takes over ffmpeg's jobs with code of its own. AAC has only a paid standard, so the encoder writes
what the decoder learned by observation and no more, and its choices are measured rather than
copied. Against ffmpeg 9.0.2's AAC encoder and AudioToolbox at the same average bit rates (five
8-second stereo signals at 44.1 kHz, five bit rates from 64 to 256 kbit/s, all decoded by ffmpeg),
Pieria's streams had a lower noise-to-mask ratio than ffmpeg's in all 25 cases, 10.7 dB lower on
average, and than AudioToolbox's in 15, 5.5 dB lower on average. They were worse than
AudioToolbox's on music from 64 to 128 kbit/s (by up to 3.4 dB), on noise from 64 to 192 (up to
1.9) and on noise bursts from 128 to 256 (up to 1.9). Their SNR was higher than ffmpeg's in 18
cases and lower than AudioToolbox's in 23, by 3.4 dB on average. The measures and the table are in
the pull request that added the encoder. Every one of 520 streams (each rate, each configuration,
three constant bit rates, an average one, three qualities and the default) decoded in Pieria's
decoder, ffmpeg's and Apple's without an error (AudioToolbox refuses 7350 Hz), with the same sample
counts in Pieria's and ffmpeg's. On 2 minutes of stereo at 128 kbit/s, one thread took 0.39 s on
an ARM64 machine, where ffmpeg took 1.46 s, and 2.35 s on a low-power x86-64 one, where it took
3.89 s; four threads took 0.17 and 1.09 s. Peak memory was 3 to 5 MB against ffmpeg's 18 and
56 MB.

Quality pass. The model's offsets, the tilt, the mid/side margin, how frames follow their
entropy and the buffer's steering were measured on twelve 8-second stereo signals at 44.1 kHz
(the five above and seven more like music: a piano of stiff strings in a room, a pad of detuned
sawtooth voices, a sung line through formant filters, plucked guitar chords, a drum kit, a loud
mix of them all, and speech-like syllables) at 64, 96, 128, 192 and 256 kbit/s, with the same
measures, by a search one constant at a time for the least sum of how far Pieria's noise-to-mask
ratio was above AudioToolbox's (counting at most 1 dB where it was below) and of any fall in
Pieria's own SNR. The MP3 model's offsets asked far more of tonal bands than the measure finds
they need, and the buffer filled and lost bits: the piano, the sung line and the pad came out
1.4 to 5.2 dB worse than AudioToolbox's, and average rates left 1 to 3% of their bits unspent.
With the measured constants, Pieria's NMR was lower than before in all 60 cases, lower than
AudioToolbox's in 30 (21 before) and than ffmpeg's in all 60 (55 before); its SNR rose in 47 and
fell by up to 3.3 dB on the tones and 1.4 dB on the sung line. On twelve signals left out of the
search (the same kinds from other seeds, an organ and a choir), its NMR was lower than before in
58 of 60 cases (0.5 dB higher on the organ at 128 kbit/s), than AudioToolbox's in 28 (20 before)
and than ffmpeg's in 58 (54 before). Measured and not kept: the sine window in every frame (0.2
to 0.4 dB better on the piano, up to 22 dB worse on tones), the bandwidth looked up at 15% less
or 20% more bit rate (worse, or within 0.1 dB on average), and the threshold in quiet held from
10 or 12 kHz up (better on the piano and the sung line, worse overall).

Temporal noise shaping, added after that pass: on the same twelve signals and five rates it
lowered the noise-to-mask ratio on the noise bursts by 0.34 to 0.72 dB and on the band signal by
1.3 to 1.7 dB, by up to 0.08 dB on the rest, and raised it by 0.01 dB at most; the SNR moved by
0.25 dB or less but on the tones (up 2.0 to 5.7 dB to 192 kbit/s, down 2.1 at 256). The share
kept was measured: leaving 70% of the energy let filters onto the speech-like signal and raised
its ratio by 0.3 to 0.7 dB, 50% by up to 0.2 dB, while lowering the bursts' and the band's by
0.05 to 0.2 dB more than 35% does; from 35% no signal got worse. Short windows' filters added 0.1
to 0.3 dB on the bursts and the band signal. Filters from 3 kHz rather than 1.4 helped the
bursts less and made the band signal and the speech worse. AudioToolbox runs its filters down
the lines (`aac-encoding.md`); down the lines, a filter the decoder stops at a lower max_sfb
would start from other lines than the encoder's.

Intensity stereo, which AudioToolbox writes in most of its streams up to 128 kbit/s
(`aac-encoding.md`), was tried with temporal noise shaping in: a pair's bands from 3.3, 6 or 8.8
kHz up taken as the first channel's lines scaled, where that left the second channel off by at
most one to ten times its allowed noise; and the bands from 11.5 kHz up in a bandwidth widened by
30 to 50%, at 64 to 128 kbit/s. Every setting raised the noise-to-mask ratio on average, by 0.27
to 0.73 dB, so it isn't written.

Voice at low bit rates. A blind listening test of seven 15-second music clips at 44.1 and
48 kHz (singing, piano, drums), Pieria against ffmpeg's encoder and AudioToolbox at 64, 96 and 128
kbit/s, ranked Pieria's last in 7 of 7 sets at 64, 6 of 7 at 96 and about even at 128, the voice
heard as rough, though its noise-to-mask ratio was close to AudioToolbox's and 3 dB under
ffmpeg's. Decoded and measured on the same clips, the cause was holes: at 64 kbit/s, 11% of the
audible (frame, band) cells from 4 to 8 kHz and 71% from 8 to 11 kHz came out 8 dB or more below
the input, and 26% of its noise-like cells from 4 kHz decoded as a few lone lines, against 0.0 to
0.1% and 3 to 4% for the other two (at 96 kbit/s, 16% from 8 to 15 kHz, and 15% lone lines). As
the offset rose, the higher bands' noise came over their energy and they were left at zero or
kept as a few values, frame by frame. ffmpeg fills such bands with noise (45 to 61% of its bands
from 4.1 kHz at 64 kbit/s on one clip), and AudioToolbox codes 64 kbit/s at 32 kHz
(`aac-encoding.md`). Counting these cells ranks Pieria's streams last in all 7 sets at 64 and at
96 kbit/s, as the ear did, and at 128 too, where the counts are a ninth of 64's.

With noise bands, the threshold in quiet held from 12 kHz and the buffer spent at the end, the
cells lost at 64 kbit/s fell to 0.3% from 4 to 8 kHz and 0.5% from 8 to 11 kHz, within half a
percent of the other two's, and the lone lines to 0.9% (0.3% at 96, 0.2% at 128), fewer than
theirs. The bandwidth that holds its level rose from 10.3 to 13.2 kHz at 96 kbit/s and from 12.1 to
14.3 at 128. The noise-to-mask ratio, which counts a noise band's lines as noise, rose from 5.2 to
8.7 dB at 64 kbit/s, 2.4 to 6.3 at 96 and -0.4 to 2.9 at 128 (ffmpeg's: 7.9, 6.0 and 3.4), while in
the voice's bands from 1.5 to 4 kHz it fell by 0.5, 1.1 and 0.5 dB. Measured and not kept (in runs
that read the three 44.1 kHz clips as 48 kHz): noise bands from 5 or 7 kHz (1% and 15% of the cells
from 4 to 8 kHz stayed holes); below 3 dB rather than 6 (a few more lone lines) or below 9 or 12 dB
(0.7 and 1.3 dB more noise at 96 kbit/s, the holes the same); tonality up to 0.15 (more holes: 1.6%
from 4 to 8 kHz against 1.0) or 0.5 (within 0.4% of 0.3 by every count; 0.3 takes fewer voiced
bands as noise); the tilt at 0, 0.25 or 1 (trading the voice bands' ratio against the whole's by up
to 0.5 dB); the threshold in quiet held from 10 kHz (0.1 dB more noise) or 14 (2.5% lone lines left
at 96 kbit/s). Coding every band at most 1 dB under its energy, rather than noise bands, ended the
holes but raised the ratio from 1.5 to 5 kHz by 4 to 5 dB at 64 kbit/s on three clips, and at most
3 dB under overran the bit rate by 6%. Average rates came out 0.2 to 0.4% under on these clips
(63.7, 95.8 and 127.8 kbit/s as MP4 reports them), the buffer's 30% never spent; they now come out
at 64.0, 96.0 and 128.0.

Noise bands decode at the input's level. Each only-long frame's noise bands on the seven clips at
64 and 96 kbit/s (178,000 bands), transformed back from the decoded output with the frame's window,
came out 0.00 dB from the input's band energy on average, 0.37 dB either way, and 0.75 dB at most,
half the 1.5 dB step of a noise energy; Pieria's decoder, ffmpeg's and afconvert's gave the same
energies to 0.005 dB.

Low bit rates' masks. A second blind test, of the same clips at 64 and 96 kbit/s after the noise
bands, came out tied but for one set: a voice at 64 kbit/s, Pieria's last. On that clip, sibilants
loud from 4 to 8 kHz over a strong bass were sent as noise bands, which lose their level's pulsing
within a frame (in one passage, the error from 4 to 7 kHz was 0.6 to 4.2 dB over the signal, where
ffmpeg's was 18 dB under it at 5.9 kHz and AudioToolbox's 9 to 13 dB under), while the bands from
160 to 350 Hz were coded 16 to 19 dB under the measure's mask (AudioToolbox's 10 to 11). The masks'
scaling by lines per Bark, and the noise offset's rise to 18 dB at Bark 0, both keep the narrow low
bands far under their masks, a fair trade when bits are plenty that starves the higher bands when
they are short. At a constant or average bit rate both now take a power of 0.75 at 32 kbit/s a
channel (64 for stereo), rising to 1 at 64 a channel, so 128 kbit/s stereo is unchanged; a quality
keeps them whole, as it sets its offset from the masks with no bits to share (quality 9's SNR on
the test signal fell from 13.6 to 0.8 dB with them at half). On the seven clips the noise-to-mask
ratio fell from 8.7 to 8.3 dB at 64 kbit/s (ffmpeg 7.9, AudioToolbox 5.0) and from 6.3 to 5.9 at 96
(6.0, 2.0), on every clip; in the voice's bands from 1.5 to 4 kHz it went from -0.5 to -0.6 dB at
64 (ffmpeg 0.7, AudioToolbox 0.6) and rose from -5.1 to -4.4 at 96 (-3.0 both). A measure of the
highs' shape in time, the 256-sample levels from 4 kHz up within each 1024-sample frame against the
input's, in bands within 6 dB of the frame's loudest from 200 Hz up, went from 3.2 to 2.6 dB off at
64 kbit/s (ffmpeg 1.6, AudioToolbox 1.1) and from 1.48 to 1.41 at 96 (1.0, 0.9); on the voice clip,
from 3.2 to 2.8 at 64. That was a power of 0.75 at 32 kbit/s a channel. It is now the bit rate per
channel over 64 kbit/s, from 0.5 to 1: half at 64 kbit/s stereo, three quarters at 96, and still 1
from 128, whose streams came out byte for byte the same. Against 0.75 on the seven clips: the
noise-to-mask ratio fell from 8.3 to 7.7 dB at 64 kbit/s and from 5.9 to 5.4 at 96, and the highs'
shape from 2.6 to 2.0 dB off at 64 (the voice clip 2.8 to 1.8) and from 1.41 to 1.25 at 96, both on
every clip; in the voice's bands from 1.5 to 4 kHz the ratio rose from -0.6 to 0.3 dB at 64 and
from -4.4 to -3.7 at 96, still under ffmpeg's and AudioToolbox's (0.7 and 0.6; -3.0), and the SNR,
most of it the bass's, fell from 13.7 to 13.0 dB at 64. In the sibilants' passage the error from 4
to 6 kHz is now 6 to 10 dB under the signal, against 1.8 dB over to 0.7 under at 0.75. With fewer
noise bands, the noise bands' level test reads six seconds of its signal rather than three (518
bands, 286 in three). Measured and not kept: no weight at all (the voice's bands 3.6 to 7.1 dB
worse than before), keeping noise bands off the frame's loudest bands (more holes) or off frames
whose highs' level varies by 3 to 6 dB across the short windows (no better, the bands then coded
coarsely). Encoding took 5.6% longer at 64 kbit/s than before the masks changed, 2% of it from 0.75
to 0.5, and no longer at 128.

Date: 2026-12-11
