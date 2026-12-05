# MP3's Huffman code books, measured from two decoders

`pieria-mp3`'s code books (`src/tables/huffman.rs`) are measured from ffmpeg 9.0.2's MP3 decoder
(`-c:a mp3float`) and Apple's AudioToolbox (`-c:a mp3_at`), both black boxes, by
`src/tables/measure_huffman.py`, which writes the file and gives the same file on every run.
Nothing was copied from a standard, a transcription or a decoder's source
(`docs/decisions/mp3-and-aac-sources.md`).

## How

A crafted MPEG-1 mono granule (44.1 kHz, gain 180) holds one pair: `big_values` 1, all three
regions on the table under test, and `part2_3_length` the length of the bit string being
tried, followed in the main data by 24 zeros or 24 ones that the granule doesn't own. Both
decoders read past `part2_3_length` when a codeword needs more bits, so a bit string is a whole
codeword (its signs and linbits included) exactly when the output is the same with either fill.
A tree walk tries "0" and "1", and extends every string that isn't whole by one bit each way,
until every branch ends. Both decoders must agree on every step.

Each whole codeword's two values are read from its output by least squares against the outputs
of a value of 1 on line 0 and on line 1. Those come from table 1 itself: its walk ends in 9
codewords whose outputs are silence (the zero pair), four single lines (two pairs of opposite
sign) and four sums of them; the single line with the lower frequency peak (5 Hz against 57
Hz) is line 0, and the codeword whose sign bit is 0 sets the polarity. The magnitudes read
back cluster at 31 levels, 0 to 30, which give the values by rank (`mp3-scale.md` measures that
level q is q^(4/3)). Every value is read within 2% by both decoders and to 1e-4 by ffmpeg's.

The count1 tables end where `part2_3_length` does, so the walk there takes a string as whole
when its four values land on lines 0 to 3 whatever bits follow; a string that lands on lines 4
to 7 only has passed the zero quadruple's codeword, which is then known. ffmpeg's decoder drops
a quadruple cut off by the end of `part2_3_length`; AudioToolbox's reads on and keeps it. Pieria
follows ffmpeg there.

## Results

- Tables 0, 4 and 14 read no bits and give zeros (both strings of one bit are whole, silent).
- Tables 1 to 13 and 15 are 4, 9, 9, 16, 16, 36, 36, 36, 64, 64, 64, 256 and 256 codewords
  long (values 0 to 1, 2, 2, 3, 3, 5, 5, 5, 7, 7, 7, 15 and 15); the longest is 19 bits
  (table 13). Every code is complete (the lengths' Kraft sum is 1).
- After each codeword come, for each value in turn, its sign bit if it isn't zero: 0 positive,
  1 negative. Every one of the 7,927 whole pair codewords walked follows this.
- Table 16 has values up to 16 and table 24 up to 30: a value of 15 is followed by linbits
  (1 and 4), most significant first, before its sign. Tables 17 to 23 take table 16's code with
  2, 3, 4, 6, 8, 10 and 13 linbits, tables 25 to 31 table 24's with 5, 6, 7, 8, 9, 11 and 13: the
  linbits are the zeros after (15, 0)'s codeword, then a sign, that first make a whole
  codeword, and all 287 codewords of the base table (escaped ones with linbits 1 and 2) decode
  to the same values in each.
- Count1 table 0 has codewords of 1 to 6 bits, table 1 of 4 bits, 16 each; after each come the
  signs of its nonzero values in order.
