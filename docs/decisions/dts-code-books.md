Decision: The two DTS code books ETSI TS 102 114 leaves out, D.10.1's ADPCM prediction
coefficients and D.10.2's high-frequency vectors, are measured from ffmpeg's DTS decoder run as
a black box: crafted core frames select each entry in known surroundings, and the entry is
solved back out of the decoded PCM through the specification's own filter bank. Every entry is
measured at least twice, in different surroundings, and is taken only if every measurement
lands within a small distance of the same integer, the form D.10 says the entries have.
`crates/pieria-dts/src/tables/measure.py` does this and writes the tables as Rust; it reads only
ffmpeg's output and tables the specification prints. `docs/observations/dts-tables.md` records
the search for a published source and the method.

Why: No published source prints them. The specification, DTS's patents and DTS's white paper
describe both books but print neither, and the AES paper on the format is paywalled. The
code books are DTS's data, fixed by the format so that every decoder gives the same audio, not
part of FFmpeg's code; measuring them from a decoder's output is observation of a black box, as
`codec-headers-free-specs.md` allows for formats without a free text and as the other
observations do. FFmpeg's source isn't read, so nothing of its code is copied or adapted. Without
the tables, frames that use either tool would stay undecodable, and ffmpeg's own encoder uses
ADPCM when asked. The measurement is exact: the entries come out within 0.10 (ADPCM) and 0.0003
(vectors) of their integers, the first ADPCM entry matches the example D.10.1 gives, and
streams decoded with them match ffmpeg's decoder to within its rounding.

Date: 2026-12-05
