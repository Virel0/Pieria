Decision: Pieria decodes Dolby TrueHD with its own decoder, `pieria-truehd`, written from public
documents where they reach and from observation where they don't, and bit-exact against
ffmpeg's decode. It gives the largest presentation of up to eight channels a stream carries in
every substream up to its last (the 8-channel one in substreams 0 to 2, else the 6-channel one
in substreams 0 and 1, else the 2-channel one in substream 0): for a stream with Dolby Atmos,
the 7.1 or 5.1 bed players get. The substream with Atmos's objects isn't decoded. 24-bit
samples, in the presentation's channel order. Every check the stream carries is made, and a
failed one is an error: the check nibble, the major sync's CRC, each substream's parity and CRC,
each restart header's CRC, and the lossless check of the samples before it in each restart
header of the substream that completes the presentation.
After an access unit that fails, every unit is refused until each substream decoded has had a
restart header again, as decoding needs what the failed unit would have left; the decoder then
starts as new. Starting at a restart header without the history before it gave the same samples
at every restart point of the six Dolby streams observed. A restart header whose lossless check
fails is applied and its unit decoded, as its own data passed their checks, but the unit is
refused to report the samples before it, and decoding goes on. A unit's sync and CRCs are
checked before anything about its form, so damage always reads as damage. The description's
rules for restart headers are kept: a unit with a major sync has one at the start of every
substream's segment, and a unit without has none, as the directory's flag says; a unit that
breaks them is damage.

What was never observed is refused rather than guessed. Forms that restart headers and major
syncs give are refused as unsupported, which ends a stream: the extra error protection, a matrix
wider than its substream's channels, substreams coding other channels than those observed
(substream 0 channels 0 and 1, or channel 0 alone, substream 1 channels 2 to 5, substream 2
channels 6 and 7), a restart header after a segment's first block, presentations carried in some
substreams but not those before them, and more than 8 channels. What block headers and samples
give is refused as damage, as damage that passes a segment's checks could give it too: negative
output shifts, more than 24 LSBs, and samples outside 24 bits. A segment without a parity and CRC
is refused as damage too, as nothing tells it from a false sync. Codes the description calls
illegal are errors.

The lossless check has a limit: it rejects samples only after they have gone out. A whole unit
lost without a trace, or damage that passes a segment's parity and CRC (about one time in 2^16),
gives wrong samples as decoded audio until the next restart header, whose check then fails.

`pieria-audio` decodes TrueHD from raw files, Matroska, MP4 and transport streams, where a
Blu-ray stream's packets also carry an AC-3 stream's frames, dropped where they come before or
between TrueHD access units whose checks pass (a unit whose checks pass is never taken for one).
Since TrueHD's checks rule out false syncs, a raw file or transport stream refuses a form not
observed as Matroska and MP4 do, and a unit that seems to run past the end of the data is stepped
over like other damage rather than ending the stream. A unit whose checks pass but that doesn't
decode is stepped over whole, in a raw file or transport stream as in a Matroska block or MP4
sample of several units, so that only that unit is lost. The `truehd` crate
isn't used.

Since 2026-12-13 the decoder is arranged for speed, giving the same samples and the same errors
at the same places as before: matrices applied a matrix at a time over a block, skipping zero
coefficients; a bit reader that holds its next bits in a word; filters set up once a block; the
segment CRC eight bytes at a time; and no allocation per access unit. It uses no vector
instructions by hand and no threads: an access unit is a few microseconds of work, and a
channel's prediction waits on its previous sample. It decodes the Dolby streams in 0.84 to 0.94
times ffmpeg's wall time on low-power x86-64 (four of the six timed there), where main took up to
1.11 times, and in 0.18 to 0.30 times on desktop-class aarch64, with far less memory on both
(`docs/benchmarks/2026-12-13-truehd-speed.md`), so it meets the speed rule
(`speed-and-memory.md`).

The sources, and what each gave:

- **Dolby, "Dolby TrueHD (MLP) high-level bitstream description" (7 February 2018)**, read from
  the Internet Archive's copy of Dolby's developer site: the access unit, the check nibble, the
  major sync's fields (sample rate, presentations, channel assignments, substream count,
  signature, flags) and its CRC, the substream directory, the substream segment with its parity
  and CRC, the restart header's fields and CRC, the block's two leading flags, the last-block
  flag, the stream terminator, and the channel names. It says it doesn't cover the coding itself.
- **US 6,611,212 B1** (Craven, Law, Stuart; "Matrix improvements to lossless encoding and
  decoding"): what the primitive matrices do (a channel replaced by a sum of all channels with
  coefficients from −2 to 2, 14 fractional bits, rounded to a quantisation step), the bypassed
  bit, the two 8-bit dither channels from a 23-bit register moved on by 16 bits a sample, the
  output shift, the channel assignment, and the lossless check (each sample rotated by its
  channel number, exclusive-ored, its three bytes folded into one).
- **US 6,664,913 B1** (Craven, Gerzon; "Lossless coding method for waveform data"): prediction
  with an FIR filter on past samples and an IIR filter on past residuals, quantised to whole
  steps, and Huffman-coded residuals.
- **Observation**, recorded in `docs/observations/truehd-decoding.md`: the block header's fields,
  order, widths and presence bits; the matrix block's two forms; the three Huffman codebooks; how
  a residual is put together; the filters' rounding and the IIR filter's input; the defaults
  after a restart; the dither register's exact update; the noise table, its register and its
  indexing; the terminator's added samples; which interval the lossless check covers. ffmpeg
  9.0.2 was run as a black box on crafted streams and on six Dolby streams, five with Atmos.

Skipped: the AES papers on MLP (Gerzon, Craven, Stuart, Law and Wilson, "The MLP lossless
compression system", AES 17th conference, 1999; Craven and Gerzon, "Lossless coding for audio
discs", JAES 44(9), 1996) and Dolby's AES papers on TrueHD, which the AES sells; the DVD-Audio
book's MLP reference, which isn't free. No decoder's code was read: not FFmpeg's, nor VLC's,
GStreamer's, Kodi's or the `truehd` crate's.

Why: Mneme converts TrueHD to E-AC-3 or FLAC for Apple's players, and Melete converts it for
Mneme until it can, so Pieria needs a TrueHD decoder. The `truehd` crate failed vetting: its
documents name no source for its syntax. No free specification covers TrueHD's coding, but it is
lossless: a layout or a rounding is right only if whole streams decode to ffmpeg's samples
exactly and the stream's own lossless checks pass, which leaves no room for a guess to hide.
Refusing what was never observed lets a host fall back to ffmpeg rather than get different audio.
The code was first written by an AI model that may have met other decoders' code, FFmpeg's
among them, in its training, so its first guesses at the block layout may have come from there.
So the parts that rest on observation were rederived on 2026-12-11 by a separate author, who
didn't read the earlier code or its history: the block header, the parameters, the matrix
block, the codebooks, the residual, the filters and their rounding, the IIR input, the defaults,
the decode flow, the test helper that crafts streams, and their unit tests. The sources were
Dolby's description, the two patents, the observations recorded before, and new black-box runs
of ffmpeg on crafted streams and on the six Dolby streams, each fact checked again
(`docs/observations/truehd-decoding.md`, "Rederivation"). The rest (the sync, the restart
header, the checks, the channel layout and the noise) came from Dolby's description and the
earlier observations. Every fact the code relies on is tied above to Dolby's document, a patent,
or an observation that confirmed it, as `docs/observations/truehd-atmos.md` does for the
probe's fields.

Date: 2026-12-11
