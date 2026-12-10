Decision: `pieria-aac` encodes AAC LC with an encoder of its own. It takes planar `f32` blocks of
any length, full scale at 1, in mono, stereo, 3.0, 5.0 or 5.1 (channel configurations 1, 2, 3, 5
and 6, the channels in the order the frames code them), at any of AAC's 13 sample rates from 7350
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

- **Psychoacoustic model**: `pieria-mp3`'s encoder's (`mp3-encoder.md`), with its constants, over
  AAC's bands: Bark spreading, tonality from spectral flatness, the threshold in quiet as the
  floor, masks scaled by lines per Bark. A short frame's band in a group may take as many times
  its quietest window's mask as the group has windows.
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
- **Mid/side** band by band where the perceptual entropy of mid and side, (L + R) / 2 and
  (L - R) / 2, each allowed half the lesser of the two channels' noise, is no more than that of
  left and right (within 0.01 bit, so equal channels flag every band); the mask field says none,
  all or each band. Intensity stereo and noise bands aren't written.
- **Quantization**: each band's coarsest step whose noise stays under its mask is found first;
  one offset for the whole frame then moves every band's step, in quarters of a 1.5 dB step that
  each band rounds at its own place among four, faster for the higher bands when the offset is
  above the masks. Each value rounds to the level whose reconstruction is nearest. A band whose
  energy is under what it may take is left at zero; scale factors are kept within 60 of each other
  by making the finer of two far-apart bands coarser.
- **Noiseless coding**: each group's books and sections are searched together for the fewest
  bits, over the smallest pair of books that holds each band and the pair after it, a band of
  zeros taking book 0 or the zero codewords of its neighbours' book.
- **Rate control**: the decoder's buffer holds 6144 bits a channel. A frame is given the bit
  rate's share times its perceptual entropy against the average so far (to the power 0.5, from
  half to twice), from what earlier frames left in the buffer, spending what the buffer can't keep, in whole bytes, as frames are written, so a frame that
  fits never takes the buffer below empty;
  the frame's offset is the lowest whose bits fit. A constant bit rate pads with fill elements
  where the buffer would overflow, so the stream holds the bit rate to the byte; an average one
  doesn't. A quality codes at offset 2q - 4 (quality 2 at the masks) within the buffer.
- **Batches and threads**: as `pieria-mp3`'s encoder, frames go in batches of 16 whose analysis
  and searches depend on each frame's own samples and whose budgets are planned in order from the
  buffer the batch starts with, so a batch makes the same bytes on any number of threads
  (`threads.md`).

The decoded stream runs 1024 samples behind the input (`DELAY`), and `finish` pads with silence
until every sample given has come out. Not written: temporal noise shaping, which ffmpeg's own
moved its noise-to-mask ratio on noise bursts by 0.11 dB at most (`aac-encoding.md`), while
with short windows alone Pieria's was lower than both encoders' there at 64 and 96 kbit/s and
between them from 128; intensity stereo,
noise bands, pulses, the sine window, configurations 4 and 7 and program configurations, HE-AAC,
and CRCs.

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

Date: 2026-12-10
