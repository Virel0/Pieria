Decision: Pieria writes fragmented MP4 for HLS with its own writer, `pieria-fmp4`, laid out as
ffmpeg's HLS muxer writes it with the options Melete's copy-to-HLS job uses
(`docs/observations/fmp4-writing.md`): an init segment with no edit list, no segment index, and
fragments whose `tfdt` carries each track's real decode time. The headers follow Apple's
QuickTime File Format and the sample descriptions 3GPP TS 26.244 and ETSI TS 102 366; the boxes
only ISO's paid standard defines are written as observed, and only in forms `pieria-mp4` reads,
so everything written reads back. Where ffmpeg's choice isn't a rule, Pieria makes its own:
the next track ID is one more than the highest (ffmpeg wrote 2 for two tracks), the compressor
name is empty rather than ffmpeg's encoder name, the handler names are fixed rather than copied
from the source, and no encoder tag is written. A codec's configuration goes in as the body of
its box, as `pieria-mp4` hands it out, and any other box the caller gives (`colr`, `pasp`) after
it. A track run whose samples after the first aren't all key frames or all not is refused: it
would need per-sample flags, which only one writer was seen using, and HLS chunks start at each
key frame. A composition offset below zero makes its run version 1, as ffmpeg's CMAF files have
it. Nothing that would need a box or offset past 32 bits is written. The configuration boxes
other containers don't carry in MP4's form are built as ffmpeg builds them: `dac3` and `dec3`
from the first access unit's frames (E-AC-3's data rate the sum of its frames' rates, every
substream a main service), `dOps` from an `OpusHead`, `dfLa` with the STREAMINFO block alone,
`alac` from the magic cookie, and `esds` with the track's ID and the bit rates given, 0 where
unknown.

Why: Players already accept ffmpeg's output from this job, so matching it byte for byte where it
can be matched is the safest way to stop running ffmpeg for it. The built boxes equal ffmpeg's
for all 18 streams compared. Every chunk of the nine
test files comes out identical to ffmpeg's. The differences are values ffmpeg copies from its
input or gets wrong, which would make Pieria's output depend on more than the frames.

Date: 2026-12-05
