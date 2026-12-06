Decision: `pieria-mp3` encodes MP3 (MPEG-1, 2 and 2.5 Layer III) with an encoder of its own. It
takes planar `f32` blocks of any length, full scale at 1, mono or stereo, at any of the nine
sample rates, and writes stereo as left and right or as joint stereo, each frame choosing mid/side
or not; at any constant bit rate the version has, or by a quality from 0 (best) to 9; with long,
start, short and stop blocks and the bit reservoir. Samples past full scale are clipped and those
that aren't numbers taken as silence. Without settings it codes joint stereo at the bit rate
ffmpeg's LAME takes when given none (128 kbit/s for stereo at 44.1 kHz).

The syntax is the one `docs/observations/mp3-layout.md` records, and every table the frames use is
the decoder's measured one (`mp3-and-aac-sources.md`): code books, band edges, scale factor
lengths, windows and the synthesis filter, which the analysis filter bank and the forward
transform undo as `docs/observations/mp3-encoding.md` shows. No encoder's or decoder's source was
read; LAME and ffmpeg ran as black boxes. The rest is this encoder's own:

- **Psychoacoustic model**, from each granule's own transform lines: each scale factor band's
  energy spreads on the Bark scale at -27 dB per Bark downwards and -15 upwards (each row scaled
  to sum to one), less an offset of 14.5 dB plus the band's Bark for a tone and 6 dB for noise
  (rising to 24 dB below 12 Bark), mixed by the band's spectral flatness counted from -5 dB, which
  is noise's; the threshold in quiet (Terhardt's formula, full scale taken as 96 dB SPL) is its
  floor. Each band's mask is scaled by its lines per Bark against the densest band's, so narrow
  bands, where a critical band's worth of noise costs fewer bits, keep less noise.
- **Bandwidth** by bit rate per channel, about LAME's at the same rates: 10 kHz at 32 kbit/s a
  channel, 16.5 at 64, 18.6 at 96, 20 from 160 (and a quality by a bit rate it stands for),
  never past 95% of the Nyquist frequency. Lines above it are left out.
- **Block switching**: an attack is 64 samples of the signal's first difference with ten times
  the energy of the most in the four runs before, in any channel; a block with one in the stretch
  its long window would spread noise back over is short, as is a block between two short ones,
  with start and stop blocks around them. Both channels switch together.
- **Mid/side** where a frame's perceptual entropy as mid and side, each band allowed the lesser
  of the two channels' noise, is lower than as left and right. Intensity stereo isn't used.
- **Quantization**: each band's coarsest step whose noise stays under its mask is found first;
  one offset (1.5 dB steps) moves every band's step together, faster for the higher bands when the
  offset is above the masks, and the global gain, scale factors and subblock gains follow
  (`scalefac_scale` where the scale factors fall short, `preflag` where it saves bits, never a
  step finer than the largest code holds). Each value rounds to the level whose reconstruction is
  nearest. A band whose energy is under what it may take is left at zero.
- **Huffman coding**: the big-values region's cut into regions is searched over every
  `region0_count` and `region1_count`, each region with its cheapest table; count1 takes the
  cheaper of its two tables. MPEG-1's `scfsi` marks the groups a second long granule shares.
- **Rate control**: a constant bit rate gives each frame its own bytes times its perceptual
  entropy against the average so far (to the power 0.5, from half to twice), from the reservoir
  as far as it reaches and spending what it can't keep; one offset for the frame is searched for
  the most bits that fit. A quality codes at offset 2q - 4 (quality 2 at the masks) and takes the
  lowest bit rate that holds the frame, with whatever reservoir there is.
- **Batches and threads**: frames go in batches of 16. Each frame's analysis and its search
  depend on its own samples alone; a batch's budgets are planned in order from the reservoir it
  starts with, each frame as if the one before took all it was given, and each search starts at
  the offset the batch before ended on. So a batch makes the same bytes on any number of threads,
  each thread taking an equal run of its frames (`threads.md`), and whatever a frame leaves only
  adds to the reservoir.

The decoded stream runs 1056 samples behind the input (`DELAY`), and `finish` pads with silence
until every sample given has come out. Not written: intensity stereo, mixed blocks, free format,
CRCs, and (until `pieria convert --to mp3` adds it) the Info frame.

Why: Melete converts music to MP3 with ffmpeg's LAME, and Pieria takes over ffmpeg's jobs with
code of its own. MP3 has only paid standards, so the encoder writes what the decoder learned by
observation and no more, and its choices are measured rather than copied. Against ffmpeg 9.0.2's
LAME at the same constant bit rates (five 8-second stereo signals at 44.1 kHz, seven bit rates
from 64 to 320 kbit/s, both decoded by ffmpeg), Pieria's streams had a lower noise-to-mask ratio
in 24 of the 35 cases, 3.8 dB lower on average, and an SNR 1.7 dB higher on average. They were
worse in the other 11: at 64 and 96 kbit/s on music and pink noise (by up to 2.8 dB), at 128 on
pink noise, at 64 on tones, and from 64 to 192 on noise bursts (up to 0.6 dB). Their SNR was
lower on pink noise and noise bursts at most rates (up to 3.1 dB), and on tones and music at 256
and 320 kbit/s (up to 8.7 dB, where LAME's reaches 47 to 73 dB). The measure is in the pull
request that added the encoder. Every one of 162
streams (each rate, mono, joint and left/right stereo, three bit rates and three qualities)
decoded in Pieria's decoder, ffmpeg's and Apple's without an error. On 2 minutes of stereo at 320
kbit/s, one thread took 0.67 s on an ARM64 machine, where ffmpeg took 0.92 s, and 2.9 s on a
low-power x86-64 one, where it took 2.5 s; four threads took 1.35 s there. Peak memory was 3 to 5
MB against ffmpeg's 16 to 56 MB.

Date: 2026-12-06
