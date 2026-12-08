# Parametric stereo in the decoder, as observed

`aac-ps-syntax.md`, `aac-ps-hybrid.md`, `aac-ps-decorrelate.md` and `aac-ps-mix.md` record how
ffmpeg 9.0.2 (`-c:a aac`) reads parametric stereo's data and makes two channels from one frame
of it. This file records what it does from frame to frame inside a whole stream: with frames
whose SBR data carries no parametric stereo data, with frames it refuses and the frames after
them, with frames without SBR, and where a stream starts. No standard text and no decoder's
source was read. The model that wrote this had met descriptions of parametric stereo decoders
in its training and used them only to choose which rules to try; each rule below is the one
whose output matched ffmpeg's, and each rejected one is listed with what it missed by.

## The method

Crafted streams: a 16000 Hz mono core of random lines, SBR reaching subband 63 at its least
energy, parametric stereo data per frame from the plans of `ps_mix_measure.py`, plus frames
without the data, refused frames, frames without SBR data and SBR headers where wanted. Each
stream was decoded whole by ffmpeg and by Pieria's `Decoder::from_adts`, and every sample of
both channels compared, as a share of ffmpeg's peak. Rules were tried in Pieria and kept when
every frame came within 1e-6. A per-slot readout (each slot's complex weight of the left
channel on the core's subbands, by least squares, as `aac-ps-mix.md` reads mixes) showed where
a frame's mix started.

`crates/pieria-aac/src/tables/ps_decode_measure.py` writes five such streams and ffmpeg's
decode of them (every 16th sample) for the tests; two runs wrote the same files.

## Frames without parametric stereo data

A frame whose SBR data has no parametric stereo data, between frames that have it, mixes the
last frame again: its envelopes, borders and values, the IPD and OPD smoothing moving on by
each envelope as if read again. It doesn't start from the last mix, though:

- **Where it starts.** It starts from the mix of the envelope row that the frame read before
  the last one ended on: if the frame before the last held two envelopes, from the last
  frame's second envelope's mix. ffmpeg keeps a mix per envelope row and starts each frame
  from the row of the envelope count it noted at the last read; a frame without data reads
  nothing, so the count is one read old. The readout of a frame without data after a frame of
  two envelopes, both OPD 2, which followed a frame of one with OPD 0, shows the turn starting
  at 1.20 eighths (the last frame's first envelope reached 1.18) and reaching 2.00 at slot 15,
  where the last frame ended at 1.82.
- **At the stream's start** the count is 0, and the frame starts from the mix the last frame
  started from: silence, after the first frame.
- **After a grid change.** If the last frame read moved between the 20- and 34-band grids, the
  frame without data moves again: the mixes carry over once more and the decorrelator and
  the phases' history start again. The stream starts on the 20-band grid, so a first frame
  on 34 bands counts as a move.
- **Frames read** start from the row of the count the frame before them held, which is the
  last mix unless frames without data came between.

Rejected: holding the last values for one envelope missed by up to 0.76 of the peak; mixing
the last frame again from the last mix, by 0.57; the same without smoothing IPD and OPD again,
by 0.16; starting from where the last frame started, by 0.60; not moving grids again, by 0.62.

## Refused frames and the frames after them

A frame the reader refuses passes the mono signal to both channels and changes no mixing state
(`aac-ps-mix.md`). What it leaves for the frames after it:

- **Frames without data after it** pass the mono signal too, until a frame mixes. Mixing the
  last frame again missed by 0.83.
- **Its envelope count.** A frame refused after its envelope count counts as having held that
  many envelopes, for where the next frames start. The count is read before the check for a
  header, so a frame refused for having none counts too.
- **Frames without a header after it** are read by the header in force and refused: they pass
  the mono signal, but their rows, their envelope count and their IPD and OPD flag (on when
  read, off when turned off) carry on to the frames after them. A header then mixes again.
  Refusing them unread missed by up to 0.9.
- **The header in force** *(2026-12-08)* is what the headers read left, field by field, a
  refused frame's included: a refused frame with a header leaves its IID mode, its ICC mode
  and its extension flag as far as it read them, and the frames after it are read by those.
  The rule first recorded here, the header before the refusal, fitted refusals without a
  header; after a refused header of 34 IID and ICC bands, frames coded for it then missed by
  0.07 to 0.9 at the next header (24 streams of `c2.py`, scratch). An IID or ICC mode of 6 or
  7 turns its part on, with the last mode a header coded it with, and refuses the frame
  before the envelope count, which counts nothing.
- **Its IPD and OPD flag** *(2026-12-08)* counts once its extension's flag is read: a frame of
  no envelopes that turns IPD and OPD on and is then refused for the IID value it holds
  (`aac-ps-syntax.md`) leaves them on. The random plan below that missed by 0.43 came to
  this: four frames, a frame of fine IID values, one turning IPD and OPD off, a header of IID
  mode 0 in a frame of no envelopes that holds a value past 7 and turns them on, then a
  header without the extension. Over 8 random fills of each of 18 first headers, the plans
  with fine IID (the only ones that hold a value past 7) missed in 2 to 7 of 8, by up to
  0.45; all came within 1e-6 with the flag kept.
- **Data read past its extension** *(2026-12-08)*: a frame that reads past the bits its SBR
  extension gives it is refused after it was read whole, so it counts the envelopes it holds,
  its IPD and OPD flag and its grid (`aac-ps-mix.md`), as a frame read but not mixed. A header
  that ends its frames' extensions short (the flag set, no extension coded) gives such frames;
  counting the envelopes it coded instead missed by 0.6 to 1.0 at the next header. ffmpeg reads
  on past the end of the data as it does for SBR (`aac-sbr-invf.md`): the END element's three
  ones, then zeros. Refusing a frame that runs off the data's end unread missed by 0.29.

These explain both cases `aac-ps-mix.md` left open: the 9e-2 miss at a header after a refusal
while IPD and OPD were off was the row it started from.

## Frames without SBR

- **A frame without SBR data,** or SBR data refused (a level below 0), or SBR data without a
  header after SBR turned off, mixes the last frame again as above. ffmpeg reads no parametric
  stereo data from SBR data it refuses or can't read: reading it anyway missed by 0.50.
- **The mixed channels end at SBR's range.** Both channels have nothing above the frame's SBR
  range: above subband 31 in a frame without SBR, above the range's end where a header
  narrows it. Without that, a frame without SBR data missed by 1.4e-4, a narrowing header by
  2.0e-2.

## Where a stream starts

- **A mono stream that never carries parametric stereo** decodes to two channels the same, as
  before. One whose data starts later is the same until then, and then fades in from silence
  as at a stream's start: the decorrelator and the mixes are still as they started.
- **Entered mid-way:** AudioToolbox's 3-second HE-AACv2 stream (69 frames, SBR headers in
  frames 0, 1, 23, 44 and 65) cut to start at frames 3, 30 and 50 decodes within 6.7e-6, 5.5e-6
  and 7.2e-7 of ffmpeg's peak: two channels the same until an SBR header, and until a frame
  with a parametric stereo header, as the reader refuses data before one.
- **A config whose parametric stereo flag is clear** (the `0x548` extension with its flag 0)
  gives one channel; ffmpeg warns that parametric stereo was "signaled to be not-present but
  was found" and decodes the core's SBR alone.

## The whole decode

| Stream | Frames | Largest difference, share of ffmpeg's peak |
|---|---|---|
| AudioToolbox's `at-hev2-stereo-44k-sine.aac` | 11 | 1.2e-6 |
| AudioToolbox's 3-second HE-AACv2 stream (local) | 69 | 7.4e-6 |
| `ps-decode-{a,b,c,late,r0}.aac` | 16 each | 9.0e-7 |
| 120 random plans of 16 frames (scratch) | 1,920 | 1.1e-6 |
| 200 harder random plans of 16 frames (scratch) | 3,200 | 1.1e-6 |
| `ps-decode-{d,e}.aac` | 16 each | 7.6e-7 |

The random plans mix headers of every mode, envelopes of every shape, IPD and OPD read, off
and kept, frames without data and refusals of four kinds. *(2026-12-08)* The one plan that
missed, by 0.43, is explained above; all 120 now come within 1.1e-6. A harder set of 200
random plans (scratch) adds headers with IID and ICC both off, refused frames with their own
header followed by frames coded for it, and ICC mode 6: before these rules 44 of them missed,
by up to 0.93; all 200 now come within 1.1e-6. The two streams `ps-decode-d` and `ps-decode-e` hold a case of each rule.

## What isn't covered

- SBR data that a frame refuses after reading as far as parametric stereo's extension, for a
  reason other than a level, wasn't tried.
- AudioToolbox wasn't compared beyond its own files.
