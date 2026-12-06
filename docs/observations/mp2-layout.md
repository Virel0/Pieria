# MPEG audio layers I and II, observed and measured

MPEG audio's layers I and II (MP1 and MP2), like Layer III, are defined only by paid ISO
standards, so `pieria-mp3` takes them from observation (`docs/decisions/mp3-and-aac-sources.md`).
The encoder at hand is ffmpeg 9.0.2's `mp2`; no encoder at hand writes Layer I or Layer II's
joint stereo. The decoders are ffmpeg 9.0.2's (`-c:a mp1float`, `mp2float`) and Apple's
AudioToolbox (`mp1_at`, `mp2_at`), run as black boxes. `crates/pieria-mp3/src/tables/
measure_layers.py` (with `lab_layers.py`) measures everything below from crafted frames and
writes `src/tables/layers.rs`; it takes an entry only where both decoders agree.

## Header

ffmpeg's mp2 encoder, at 16 to 48 kHz and 32 to 384 kbit/s, mono and stereo (72 files), writes
the header LAME's files show (`mp3-layout.md`) with the layer field `10`. Crafted frames with
`11` decode in both decoders as 384 samples a frame: Layer I. Its encoder writes stereo frames
with mode `00`, protection off, and no Xing or Info frame.

## Method

Each probe is one crafted frame between silent ones, decoded by both decoders. AudioToolbox's
output runs 241 samples ahead of ffmpeg's for both layers (the shift at which their outputs of
the same probes agree to within one 16-bit step, 3.4e-5). The subband samples of a frame are
read back from ffmpeg's output by least squares against the synthesis filter bank Layer III's
measurements gave (`mp3-synthesis.md`), to within 4e-7; AudioToolbox's must agree to within its
16-bit steps.

- **Frame lengths.** A run of frames of one length decodes whole only at the length the
  decoders work out from the header; any other length loses frames. Searching every length
  gives it at each layer, sample rate, bit rate index and padding.
- **Allocation.** A frame of zeros with a single 1 bit: within the allocation, the bit gives one
  subband of one channel a nonzero allocation, whose scale factors and codes then read as zeros,
  so the output is that subband held at one value; past the allocation it changes nothing, as
  no subband is allocated. Moving the bit over the frame maps every allocation field: its
  subband, channel and width.
- **The rest of the frame.** With one subband allocated, a single 1 bit after the allocation
  changes either nothing (the scale factor selection, while every scale factor reads the same),
  every slot of a third of the frame by one factor (a scale factor), or the samples of one
  group of slots (a code). Each field's place and width, and which samples a code's bits reach,
  follow.
- **Classes.** A code's values over all its codes (or a spread of them for codes of more than
  ten bits) give its levels: the code of the middle level gives zero, and the values rise
  evenly. Every allocation of every layout is then read from its zero code's value, (1 - L) / L
  times the scale factor, against the classes read in full.

## Frames

- **Lengths.** Layer II's frame is 144 bytes per bit a second of bit rate, over the sample
  rate, rounded down, plus a byte of padding, at MPEG-1's and MPEG-2's rates alike (Layer III
  takes 72 at MPEG-2's). Layer I's is four bytes times 12 per bit a second over the sample
  rate, rounded down, plus four of padding. Every length both decoders take fits one integer bit
  rate per index at all three rates of a version:
  - Layer I, MPEG-1: 32, 64, 96, 128, 160, 192, 224, 256, 288, 320, 352, 384, 416 and 448
    kbit/s; MPEG-2: 32, 48, 56, 64, 80, 96, 112, 128, 144, 160, 176, 192, 224 and 256.
  - Layer II, MPEG-1: 32, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320 and 384;
    MPEG-2: Layer III's (8 to 160).
  - At MPEG-2.5's rates no length decodes in both, so Pieria refuses layers I and II there.
- **Samples.** 384 a frame for Layer I (12 slots of the filter bank's 32 subbands), 1152 for
  Layer II (36 slots). ffmpeg's encoder writes no Info frame, and both decoders give every
  frame's samples; AudioToolbox's output starts 241 samples later, as for Layer III.

## Allocation

- **Layer I:** a 4-bit field for every one of the 32 subbands. Value i gives codes of i + 1
  bits and 2^(i + 1) - 1 levels, 15 included (16 bits, 65,535 levels): both decoders agree.
- **Layer II:** five layouts, each a number of subbands (the rest silent) with fields of 4, 3 or
  2 bits, each value naming a class. Which one a stream uses depends on its version, sample rate
  and bit rate per channel, as `LAYER2_LAYOUT_OF` records for mono and two-channel streams:
  - layout 0 at every MPEG-2 rate: 30 subbands, four of 4 bits, seven of 3, nineteen of 2;
  - layouts 1 and 4 at the lowest rates per channel (32 kHz, and 44.1 and 48 kHz): 12 and 8
    subbands, two of 4 bits, the rest 3;
  - layouts 2 and 3 above them: 27 and 30 subbands, eleven of 4 bits, twelve of 3, the rest 2;
    layout 3 at 44.1 and 32 kHz from 96 kbit/s a channel, layout 2 at 48 kHz.
  - Two-channel MPEG-2 streams at index 1 (8 kbit/s) at 22.05 and 24 kHz have frames too
    short to read every field in, and the decoders' readings of them differ: refused.
- In two-channel frames each subband's field comes for the first channel, then the second;
  from joint stereo's bound up (subband 4, 8, 12 or 16 by mode extension 0 to 3, both layers),
  one field serves both channels.

## Classes and scale factors

- **Classes:** 3, 5 and 9 levels take one code for three samples (5, 7 and 10 bits), the
  sample's level the code's digits in base 3, 5 or 9, lowest first; 7 levels and 2^b - 1 for b
  from 4 to 16 take b bits for each sample (Layer I's 3 levels take 2). A code c of L levels is
  the value (2c - (L - 1)) / L times its scale factor, at every code both decoders were given.
  Codes past the last level (a grouped code of 27 or more for 3 levels, all ones for the
  others) differ: ffmpeg's goes on with the same formula, AudioToolbox's reads them as level 0.
- **Scale factors:** a 6-bit index i scales by 2^(1 - i/3), all 64 indexes within 1e-6 at the
  output. ffmpeg's own values differ from it by up to about 1e-7 at the output, differently for
  each class, from fixed-point arithmetic; Pieria uses the closed form.
- **Layer II's selection:** 2 bits for each allocated subband and channel, before any scale
  factor: 0 reads three, one for each third of the frame (12 slots); 1 reads two, the first for
  the first two thirds; 2 reads one for all three; 3 reads two, the second for the last two
  thirds.

## Order

After the header (and a 16-bit CRC where protection is on, which neither decoder checks: a
crafted frame with a wrong one decodes in both): the allocation fields, subband by
subband; Layer II's selections, then the scale factors, each subband by subband and channel by
channel for the allocated ones (each channel its own from the bound up); then the codes, one
slot (Layer I) or three (Layer II) at a time, each subband by subband and channel by channel,
one code for both channels from the bound up. Bits left at the frame's end are ignored.

## Checked

The test files (`tests/files/make.sh`): ffmpeg's mp2 encoder at 16 to 48 kHz, mono and stereo,
at bit rates that pick all five layouts, and `crafted_layers.py`'s Layer I streams (stereo,
joint stereo at every bound, MPEG-2's 24 kHz) and Layer II joint stereo stream, with random
allocations, selections, scale factors and codes. Pieria decodes all ten within 6.6e-7 of
ffmpeg and 0.69 steps of 2^-15 of AudioToolbox, with the same sample counts.
