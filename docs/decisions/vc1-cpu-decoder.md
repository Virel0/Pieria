Decision: Pieria decodes VC-1 on the processor in its own crate, `pieria-vc1`, written from
SMPTE ST 421:2013 alone, which SMPTE publishes free, with no other decoder's code read. It
decodes the Simple, Main and Advanced profiles' progressive pictures and the Advanced profile's
interlaced frame and field pictures: I, P, B, BI and skipped pictures; 1-MV, 4-MV and mixed pictures at
quarter and half sample precision with the bicubic and bilinear filters; in interlaced frames
1-MV, 2 Field MV, 4 Frame MV and 4 Field MV macroblocks and field transforms; intensity
compensation; overlap smoothing and the loop filter; every transform size and signalling level;
every `DQUANT` profile; raw and coded bitplanes; slices; `FASTUVMC`; `RANGERED` and the entry
point's range mapping. Refused as unsupported, as the first one comes: pictures coded at a
smaller size (`RESPIC` other than 0).

- **Field pictures** (clauses 10.1 to 10.4): each field is decoded into its lines of the frame,
  every pair of `FPTYPE`; P fields with one or two reference fields (`NUMREF`, `REFFIELD`),
  the second field predicting from the first of its own frame; 1-MV, mixed and 4-MV; hybrid
  prediction; `REFDIST`'s scaling of the predictors; B fields forward, backward, interpolated
  and direct, from the later anchor's field of the same parity; `DMVRANGE`; intensity
  compensation of either reference field, kept for the pictures that predict from it later
  while the frame is shown as decoded; slices, whose rows count through both fields; overlap
  smoothing and the loop filter field by field. A frame counts as one picture given out, its
  type its first field's; a second field that is missing or doesn't read is filled from the
  same lines of the anchor before. A stream's frames have two fields' whole macroblocks, which
  can be a row more than a frame's.
- **Where ffmpeg decodes field pictures otherwise, the standard is followed**
  (`docs/observations/vc1-cpu-decode.md`): a predictor taken unscaled from the other field is
  still held to the vector range (figures 119 and 127); a slice of a second field that repeats
  the picture header repeats the frame's fields and then its field's (clause 9.1.2), and a
  repeated header's intensity compensation isn't applied again; samples outside a reference
  are repeated after intensity compensation, by the reference frame's coding (clause 10.3.8);
  a colour difference plane of an odd number of lines keeps its last line.

- **Where the standard leaves room,** ffmpeg's decoder was measured as a black box
  (`docs/observations/vc1-cpu-decode.md`): a Simple or Main stream whose `STRUCT_C` has
  `Reserved6` 0, a value annex J.2 forbids and streams made before the standard carry, codes
  a subblock pattern after each `TTBLK` that names an 8 × 4 or 4 × 8 transform, and its loop
  filter has none of clause 8.6.4.1's exceptions; an intra macroblock of a P picture codes no
  `HYBRIDPRED`; interlaced frames' intra blocks are overlap smoothed on the frame's lines, a
  field-coded macroblock's blocks laid back on theirs first. Where ffmpeg and the standard
  disagree the standard is followed: `DQUANT` 2, `FASTUVMC` in B pictures, and `RANGEREDFRM`
  changing between anchors.
- **Still as the first reading has them,** with no stream to measure: `HALFQP` applies to a
  macroblock that takes `PQUANT` (off the edges `VOPDQUANT` names, or `MQDIFF` 0 where it is
  one bit) and to no other; a sync marker (clause 8.8) starts a slice.
- **One departure from the standard's text:** clause 8.6.4.1's loop filter exceptions for the
  Main profile aren't applied, as ffmpeg's pictures of every Main profile stream tried are the
  ones without them (`docs/observations/vc1-cpu-decode.md`).
- **Pictures go out in display order** (clause 5.4): a B picture once decoded, an anchor when
  the next comes or the stream ends. A skipped picture is its anchor again. Pictures before
  the first I picture are passed over, as are B pictures without their earlier anchor (at the
  start, or after an entry point with `BROKEN_LINK`). Range reduced pictures are doubled about
  128 and range mapped ones scaled as they go out, the frames kept to predict from left as
  decoded (clauses 8.1.1.4 and 6.2.15); a caller can ask for the mapping to be left to it.
- **Damage:** a slice (or a picture without slices) that can't be read to its end is counted,
  and its macroblocks from there on are filled from the same place in the anchor before, or
  mid-grey where there is none; decoding goes on with the next slice or picture. Units with a
  start code suffix the standard reserves are kept in the unit before, as the GPU front end
  keeps them. Everything a stream can make large is bounded by the limits.
- **Threads** (`threads.md`): anchors decode on the calling thread, B pictures on up to two
  workers by default; every thread count gives the same pictures.
- **Commands:** `gpu-decode --api cpu` and `--api auto` decode VC-1 on the processor from an
  elementary stream (`*.vc1`, or one that starts with a sequence header), Matroska and ASF;
  `trickplay` and `black-frames` from Matroska, ASF and transport streams; `transcode`'s
  `auto` sends the Simple and Main profiles there, and the Advanced profile wherever NVDEC
  isn't used (`transcode.md`), from Matroska, ASF and transport streams. A transport stream's
  VC-1 is its units after their start codes, sequence and entry-point headers among them.

Why: without a GPU nothing in Pieria decoded VC-1, the codec of many Blu-ray discs and of
WMV 9 files, so a host kept ffmpeg for it; and the GPUs' decoders aren't all exact
(`gpu-vc1-decode.md`). The two Simple and Main profile streams at hand (595 pictures each),
the interlaced Advanced profile stream (1080 lines, 725 frames) and the 30 frames before
another's first field pictures decode bit for bit as ffmpeg decodes them, as do 39 of 46
streams the tests write, which cover what those don't: the Advanced profile's progressive
pictures, B pictures in every profile, overlap smoothing, slices and each `DQUANT` profile. On
the seven others ffmpeg departs from the standard's text. The six frames of field pictures
the streams at hand hold (I/P and B/B pairs) decode as ffmpeg decodes them, as do 18 of the 23
streams of field pictures the tests write, which have every pair of field types with each
coding tool; on the other five ffmpeg departs from the standard, or doesn't apply range
mapping.
With its default three threads the decoder takes 0.73 to 0.86 of ffmpeg's wall time and a third
to four fifths of its memory; on one thread it takes about twice ffmpeg's time, so the speed
half of `speed-and-memory.md` isn't met there yet (`docs/benchmarks/2026-12-30-vc1-cpu.md`).

Date: 2026-12-30
