# DTS in ffmpeg 9.0.2, as observed

ETSI TS 102 114 defines the DTS core, and `pieria-dts` follows it; this records what ffmpeg's
encoder writes, which decides what its test files cover, and how ffmpeg's decoder behaves where
the specification leaves a choice open or where the two differ. It was learned by running
ffmpeg 9.0.2 as a black box on the files `crates/pieria-dts/tests/files/make.sh` makes, on a
three-minute 5.1 encode made the same way, and on frames from the crate's own test writer, and
by reading the streams back with `pieria-dts`.

## The encoder: `dca`

- It writes the core only, mono, stereo, 2/2, 3/2 and 3/2 with LFE (`AMODE` 0, 2, 8 and 9), at
  the rates of table 5-5, in frames of 512 samples (`NBLKS` 15) of one subframe of two
  subsubframes. Asked for a bit rate, it writes the next code of table 5-7 up; asked for 3000
  kbit/s, it writes `RATE` 27, which the table calls invalid.
- `CPF`, `DYNF`, `TIMEF`, `AUXF` and `EXT_AUDIO` are 0, `FILTS` is 0 (the non-perfect filter
  bank), `VERNUM` is 7 with `DIALNORM` 0, and the LFE channel is interpolated 64 times (`LFF` 2).
- Scale factors are 7-bit indexes (`SHUFF` 6). Bit allocation is 5-bit words (`BHUFF` 6) in
  some streams and Huffman codes from books B12 and C12 in others. Subband samples use Huffman
  books, block codes and plain words, with `ADJ` 0 throughout; transient modes are read but are
  all 0, and there is no joint intensity, sum and difference coding or vector quantization.
- ADPCM prediction comes only with `-dca_adpcm 1`.

So the crate's test writer makes what the encoder doesn't: transients, several subframes,
Huffman-coded scale factors and bit allocation with every book, every subband sample book with
each `ADJ`, joint intensity, sum and difference coding, dynamic range and CRC words, a `DSYNC`
word after every subsubframe, the perfect reconstruction filter and the LFE channel interpolated
128 times. ffmpeg decodes all of them; `ffprobe` needs `-f dts` to take the one with CRC
words, dynamic range words and a `DSYNC` word after every subsubframe.

## The decoder: `dca`

**Output scale.** C.3.6 leaves the filter bank's output scale (`rScale`) open. ffmpeg's output is
this decoder's filter bank output times 2^−15.5 for every primary channel, and the LFE
channel's interpolated samples times 2^−23, both within 1e-6 of those ratios. At that scale
its encoder's input comes back at its own level: tones of RMS 0.1414 in 5.1 decode to 0.1399.

**Bit allocation books.** With D.5.6's books read as printed, `ABITS` 1 to 12, every frame of
the four test files whose allocation is Huffman-coded decodes to its `DSYNC` word and matches
ffmpeg's audio; read as 0 to 11, none of their frames does.

**Agreement.** On ffmpeg's encodes the two decoders differ by up to 2.0e-6 on the test files
(an SNR of 116 dB or more) and 2.3e-6 over three minutes of 5.1 at 1509 kbit/s (117.2 dB),
8,640,000 samples per channel on both sides. Rounding this decoder's subband samples to whole
numbers brings the two 3 dB closer, so part of the difference is ffmpeg holding them as
integers.

**Scale factor adjustments.** Where `ADJ` isn't 0, ffmpeg's output is about 5e-5 quieter and the
SNR between the two drops from about 91 dB to 80 dB. Rounding the adjusted scale factor down to
a whole number in this decoder brings them back to 91 to 94 dB: ffmpeg truncates the product
that 5.4.3 says to take.

**Perfect reconstruction.** With `FILTS` 1, ffmpeg's output differs from this decoder's by up to
2e-5 at an RMS of about 0.01 (an SNR of 70 dB), not by a gain. This decoder's filter bank,
built from D.8 as printed, gives back a signal analysed by its own time-reversed responses to
within 4.5e-6, f32's rounding; ffmpeg's filter isn't the printed one to that precision.

**Dynamic range.** ffmpeg has no option for `DYNF`'s coefficients and doesn't apply them: on
the writer's frames that carry them, its output matches this decoder's with them off.

**ADPCM and vector quantization.** ffmpeg decodes ADPCM prediction and vector-quantized subbands
with the code books the specification doesn't print; `dts-tables.md` records how they were
measured from it and how it uses them. On its encodes with `-dca_adpcm 1` (mono, stereo at
44.1 kHz, 5.0 and 5.1, ten seconds each, and three minutes of 5.1 at 1509 kbit/s), the two
decoders differ by up to 5.1e-6, an SNR of 101.8 dB or more for every channel but the quiet LFE
channel (92 dB at an RMS of 0.004).
