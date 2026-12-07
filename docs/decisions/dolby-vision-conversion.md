Decision: Pieria copies Dolby Vision profile 7 as profile 8.1 when asked (`pieria-remux`'s
`Streams::dolby_vision_to_81` with `To81`, `pieria remux --dolby-vision-81`; off by default),
for players that decode only the base layer: each frame's RPU is rewritten, the enhancement
layer's NAL units (type 63) are dropped, and the track gets a profile 8, compatibility ID 1
record in a `dvvC` box, its sample entry `dvh1`. The rewrite sets `disable_residual_flag` and
clears `el_spatial_resampling_filter_flag`, drops the non-linear quantization fields, keeps the
mapping when the residual is always zero (dead zone slope and threshold zero in every component)
and otherwise makes it the identity, and gives the display management data the matrices observed
in profile 8.1 streams; extension blocks and anything after them are copied as bits. Other
profiles, and video without Dolby Vision, are copied as `--dolby-vision` copies them. A profile 7
track whose RPUs or enhancement layer are in a track of their own, a track without RPUs, a frame
without exactly one RPU, or an RPU using something reserved, is refused with an error; ffmpeg 9.0.2
has no such conversion (its `dovi_rpu` filter only strips or compresses RPUs), and its copy keeps
profile 7's record and RPUs as they were. The RPU reader and writer
(`pieria_headers::dolby_vision::rpu`) are Pieria's own, written from Dolby's published patents
US 10,701,399 B2 (annex A) and US 10,587,897 B2 and from ETSI GS CCM 001, with the RPU's prefix
byte, the layout of `nlq_pred_pivot_value` and profile 8.1's matrices taken by observation
(`docs/observations/dolby-vision-rpu.md`). The `dolby_vision` crate isn't used.

Why: Mneme plays profile 7 files on devices that decode one layer, and Melete can convert ahead
of time for them. The crate does the same conversion but was turned down: its RPU syntax cites no
source, and crafted RPUs make it panic (a polynomial with linear interpolation reaches
`unimplemented!`) or allocate whatever an exp-Golomb code asks (the extension block count and a
reserved block's length size allocations before any check), which a library reading untrusted
files can't have. The patents give almost all of the syntax, and the three gaps could be settled
by observation, so the conversion needs no new dependency and every length it reads is bounded
by the data.

Date: 2026-12-06
