Decision: `pieria_aac::ps::Reader` reads parametric stereo's data, frame after frame, with the
layout and code books `docs/observations/aac-ps-syntax.md` records, and carries from frame to
frame what ffmpeg carries: the last header, the last IID and ICC modes, a row of values per
envelope, and how many envelopes the last frame held. Each frame gives its rows in steps as
coded, after the deltas across frequency and time. Where AudioToolbox differs, in how rows carry
across mode changes, appended envelopes and empty frames, it follows ffmpeg.

It refuses what ffmpeg refuses: data before any header, IID and ICC modes 6 and 7, coded borders
that fall, IID or ICC values out of their range (and fine IID held by a frame of no envelopes
under a coarse header), an extension that runs past its count, and data that runs past the bits
its SBR extension gives it. A refused frame clears the header and zeroes the rows, so later
frames are refused until a header comes, as ffmpeg decodes them without parametric stereo; the
IID and ICC modes its header read stay, as they do in ffmpeg.

After a refusal, frames without a header are read by the header in force before it, as ffmpeg
reads them, and refused: their rows, envelope count and IPD and OPD flag carry on
(`aac-ps-decode.md`). `pieria_aac::sbr` finds the data: the extended data's first ID must be 2,
as ffmpeg reads parametric stereo nowhere else.

Why: parametric stereo's only definition is a paid standard, so its layout is observed
(`mp3-and-aac-sources.md`), and ffmpeg is the decoder Melete's jobs ran on. The data is untrusted
input: the reader allocates nothing, sizes nothing from the stream beyond fixed bounds, and is
fuzzed (`fuzz/fuzz_targets/ps.rs`).

Date: 2026-12-07
