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
- **Frames without a header after it** are read by the header in force before the refusal, as
  if it were still there, and refused: they pass the mono signal, but their rows, their
  envelope count and their IPD and OPD flag (on when read, off when turned off) carry on to
  the frames after them. A header then mixes again. Refusing them unread missed by up to 0.9.
- An IID mode of 6 or 7 refuses its frame before the envelope count, which counts nothing.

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
| 120 random plans of 16 frames (scratch) | 1,920 | 119 within 1e-6 |

The random plans mix headers of every mode, envelopes of every shape, IPD and OPD read, off
and kept, frames without data and refusals of four kinds. One plan misses from a header
(IID mode 0, ICC off, no extension) that keeps IPD and OPD on after a long history, by 0.43 for
four frames, until a header with the extension: not explained. *(2026-12-08)* Shrunk, it takes
four frames: a 34-band frame that reads IPD and OPD, a frame that turns them off, a header
moving to the 20-band grid (IID mode 0, ICC off) in a frame of no envelopes that reads the
extension, then a header without the extension. The last frame differs by 0.06 to 0.09 of the
peak, in QMF subbands 0 to 6, where IPD and OPD apply. Starting on the 20-band grid, turning
them off in both first frames, or giving the third frame one envelope instead of none, each
matches. Two rules tried there didn't change it: a frame of no envelopes leaving IPD and OPD
off, and turning them off leaving their stored values.

## What isn't covered

- The random plan above.
- SBR data that a frame refuses after reading as far as parametric stereo's extension, for a
  reason other than a level, wasn't tried.
- **A refused frame with its own header** (IID and ICC on 34 bands, refused for an IID value)
  followed by headerless frames: with those frames coded for the header before it (20 bands),
  Pieria matches ffmpeg within 7e-7 over four streams, reading them by the earlier header with
  the refused header's modes kept for IPD and OPD's band count. Coded for the refused header's
  34 bands, both decoders misread them, and ffmpeg's output parts from Pieria's by 0.1 to 0.7
  from the next header; what ffmpeg reads there wasn't worked out.
- AudioToolbox wasn't compared beyond its own files.
