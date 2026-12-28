Decision: Pieria encodes H.264 and H.265 through VA-API, in `pieria-vaapi`, on the GPUs where VA-API is
the path (`gpu-per-device.md`), a segment at a time as `gpu-encode-segments.md` describes: each
segment an IDR picture then P pictures, each referring to the one before, led by the parameter
sets. The bindings are Pieria's own, as `gpu-vaapi.md` says, now also from libva 2.24.1's
`va/va_enc_h264.h`; their sizes, field offsets and bit-field packing were checked against the
headers compiled with a C compiler.

- **Session:** the first render node whose driver lists the profile (H.264 High, H.265 Main or
  Main 10) with an encoding entrypoint,
  or the node `--device` names. `VAEntrypointEncSlice` where the driver offers it, else
  `VAEntrypointEncSliceLP`. The config asks for 4:2:0 surfaces, the rate-control mode and the
  packed headers below; two pictures are in flight, each with its own coded buffer and, once a
  picture is copied in, source surface, and one more surface than pictures in flight holds the
  reconstructed pictures in turn, so no picture overwrites a reconstruction one in flight writes or
  reads. Four in flight were no faster and took more GPU memory
  (`docs/benchmarks/2026-12-25-transcode-surfaces.md`). A job's buffers and surfaces are held until
  it is over (`gpu-vaapi.md`).
- **Stream:** the same as the Vulkan encoder's: High profile, CABAC, the 8x8 transform, one
  reference frame, picture order count type 0, one slice per picture, `frame_num` and the order
  count's low bits wide enough not to wrap in a segment, `idr_pic_id` counting segments, the
  lowest level of table A-1 the size, frame rate and peak bitrate fit, cropping back from whole
  macroblocks, and a VUI with the frame rate and a bitstream restriction saying pictures come
  out in decoding order.
- **Headers:** at constant QP, where the driver takes packed sequence, picture and slice
  headers, Pieria writes the SPS, PPS and every slice header itself (ITU-T H.264 7.3) and hands
  them over as packed headers, besides the parameter buffers carrying the same values. Under
  CBR or VBR the driver picks each picture's QP, which a slice header Pieria wrote ahead of time
  can't carry, so there Pieria hands over only the SPS and PPS (where the driver takes packed
  sequence and picture headers) and the driver writes the slice headers. Otherwise the driver
  writes the slice headers from the parameter buffers; parameter sets it writes are checked
  (High profile, 4:2:0, 8-bit, frames, the size asked for) and must then stay the same, and
  where it writes none, Pieria writes them from the same parameters and puts them before each
  IDR picture.
- **Prediction:** P pictures refer to the picture before through list 0 alone. A driver whose
  `VAConfigAttribPredictionDirection` answer lacks `VA_PREDICTION_DIRECTION_PREVIOUS` is
  refused before a session opens. One that has `VA_PREDICTION_DIRECTION_BI_NOT_EMPTY` (both
  lists filled) gets H.265 inter pictures as low-delay B pictures, below; for H.264 it is
  refused. The attribute is read as the driver returns it: `vainfo` doesn't print the
  `BI_NOT_EMPTY` bit.
- **Rate control:** constant QP (the same QP for every picture), CBR or VBR, where the driver
  lists the mode; anything else is refused before a session is opened (H.265 is told apart below).
  CBR and VBR send a one-second buffer starting half full and the frame rate; VBR peaks at twice
  its average. libva takes the frame rate in 16-bit halves, so rate control refuses a rate whose
  reduced fraction doesn't fit. `--quality-level` 0 leaves the driver's default; 1 (its best) up to the number of
  levels the driver lists are passed on.
- **Pictures:** NV12 (or P010 for Main 10) in host memory, copied into each source surface through an image derived
  from it, or, where the driver can't derive one, through an image of Pieria's that the driver
  copies in (`vaPutImage`); the picture is padded to the coded size by repeating its last
  column and row.
- **Pictures lent** (Decided 2026-12-25): an encoder opened beside a decoder's picture works on the
  decoder's display, where that is on the render node wanted, and encodes the picture from the
  surface it was decoded into (`gpu-vaapi.md`). It waits for the picture first, which says whether
  decoding failed, and holds it until its bitstream was read: at most three at once. A picture from
  another display, or in a surface smaller than the coded size, is copied through host memory.
- **Below a lent picture:** H.264 encodes whole macroblocks of 16, and an H.265 decoder may write
  only up to a multiple of 8, so 1080 rows leave 8 that hold whatever was in the memory. They do
  reach the picture, as those macroblocks hold visible rows too: with black there the last 8
  visible rows lost 2 dB of luma and 5 dB of chroma, and ffmpeg's VA-API path, which leaves them,
  comes out the same. So where the
  encoder reads past what was written, those rows and columns get the picture's last ones, in the
  surface itself through an image derived from it, as a copied picture is padded. The output is then
  the copying path's, byte for byte. A processed picture comes with its edges filled already
  (`gpu-vaapi.md`). The decoder may still predict from that surface, but H.265
  clamps every reference sample to the picture (8.5.3.3.3), so it never reads what is padded.
  A driver that derives no image has such pictures copied.
  Where the decoder did write there (1920x1088 coded, cropped to 1080), what the stream holds stays:
  nothing is copied only to make the bytes equal. The bytes then differ from the copying path's, in
  those rows' content alone, and SSIM and size are level. With pure green coded below the crop, no
  green showed above it (`docs/observations/vaapi-surfaces.md`).
- **Driver answers are untrusted:** a mapped image must hold every row its layout says it has,
  within four times the picture's size; a coded buffer's list is read for at most 64 segments,
  each with a data pointer, starting at bit 0, not marked corrupt, and all of them within the
  buffer's size (400 bytes for each 16x16 block at 8 bits, 500 at 10, and 64 KiB). Each
  picture must be Annex B with slices of the kind asked for; parameter sets the driver puts
  in must be Pieria's where Pieria wrote them. A failure ends the encoder: later segments are refused. Everything the session made is
  destroyed when it's dropped, after waiting for the driver.
- **H.265:** Main from NV12 and Main 10 from P010, the same way: a VPS, SPS and PPS before
  each IDR picture (`IDR_W_RADL`), then inter pictures (`TRAIL_R`) each referring to the one
  before through the SPS's one short-term reference picture set, the picture order count
  counting pictures from the segment's start, the lowest Main-tier level of tables A.8 and A.9
  that fits, cropping back from whole minimum coding blocks, and the VUI's frame rate and
  bitstream restriction. Block sizes and tools follow the driver's
  `VAConfigAttribEncHEVCBlockSizes` and `VAConfigAttribEncHEVCFeatures` answers: the largest
  coding tree block up to 64, its smallest coding block, transforms of 4 to 32 within its
  range, SAO and temporal motion vector prediction where it supports them, any tool it
  requires, and a refusal where it requires one Pieria doesn't write (scaling lists, PCM,
  weighted prediction and the like). A driver that answers neither gets 64x64 coding tree
  blocks, 8x8 coding blocks, 4x4 to 32x32 transforms two levels deep, SAO and temporal motion
  vector prediction. Inter pictures are P slices, or, where the driver wants both lists
  filled, low-delay B slices: list 1 is built from the same reference picture set as list 0
  (H.265 8.3.4), so both hold the picture before; the slice header sends
  `mvd_l1_zero_flag` 0 and `collocated_from_l0_flag` 1, and the slice parameters repeat
  list 0 in list 1. References are marked `VA_PICTURE_HEVC_RPS_ST_CURR_BEFORE` in both kinds.
  Bindings from
  libva 2.24.1's `va_enc_hevc.h`, checked the same way. H.265 is encoded only where the
  driver takes constant QP and packed sequence, picture and slice headers, with Pieria
  writing all of them: libva's H.265 sequence parameters carry neither the SPS's picture order
  count length nor its reference picture sets, so slice headers a driver wrote couldn't be
  trusted to match Pieria's SPS. Anything else is refused before a session opens.
- **H.265 at a bitrate** (Decided 2026-12-27): Pieria picks each picture's QP and the driver stays
  at constant QP. Under its own CBR or VBR the slice QP is the driver's, which a slice header
  written ahead of time can't carry, while libva has no way for a driver to say it rewrites one.
  Nothing looks ahead: a picture is taken to be as hard as the last ones of its kind, its bits
  halving every six steps of QP, and the QP is the one at which a key picture and the pictures up
  to the next spend what the rate brings in, less what is owed. What is owed is paid back over one
  second at CBR and four at VBR. From the second picture in a row that is 1.5 times as hard as
  expected, the estimate follows faster. A one-second buffer filling at the peak (twice the average
  at VBR) is kept from running dry: a key picture may take 60 % of what it holds by its estimate,
  and an inter picture 4 % past what the peak brings in. Key pictures are 2 finer. Each key picture
  is waited for, and the first is encoded once more where its size is over 1.4 times from what it
  was taken to need; a later one only where it is past what the buffer holds. The sizes are read
  back in a fixed order, so the same pictures give the same stream.
- **Such a stream has 14 picture parameter sets**, for QP 11, 14 and so on to 50, and each picture
  refers to the one within a step of its own QP. With one set at QP 26, the Intel driver measured
  wrote pictures at QP 44 five times as large as with one at QP 44 (30 kbit and not 6), so 1 Mb/s
  came out as 1.3. It did the same for ffmpeg. All the sets lead every segment and are in the
  `hvcC` record.

  On that Intel driver, 90 s of a film at 720 lines and 24 frames a second, a key picture every six
  seconds, and at VBR unless said:

  | asked | got | worst second |
  |---|---|---|
  | 0.6 Mb/s (480 lines) | 1.001 | 2.32 |
  | 1 Mb/s | 1.002 | 2.36 |
  | 1 Mb/s, CBR | 0.997 | 2.18 |
  | 3 Mb/s | 1.001 | 1.76 |
  | 3 Mb/s, CBR | 0.981 | 1.86 |
  | 8 Mb/s | 1.001 | 1.70 |

  "Got" and "worst second" are in times the rate asked for. 24 s of it had an SSIM against the
  source of 0.9870 at 3 Mb/s and 0.9750 at 1 Mb/s, where ffmpeg's `hevc_vaapi` had 0.9859 at
  2.74 Mb/s and 0.9709 at 0.99 Mb/s, and constant QP 22 had 0.9873 at 2.92 Mb/s.
- `pieria gpu-encode --api vaapi` encodes through it, `--codec h265` for H.265 and
  `--pixel-format p010` for Main 10, with the same options and summary as
  Vulkan's, plus who wrote the headers and whether the low-power entrypoint was used.

Why: AMD's integrated GPUs and older Intel ones encode through VA-API by default and through
Vulkan Video only behind driver debug switches, if at all (`gpu-per-device.md`), so this is
their encoder. Writing the headers itself keeps the stream the same on every driver that takes
packed headers, puts the parameter sets before every segment, and lets the tests read back
exactly what was sent; drivers that take none still work, as the driver's own slice headers
follow the parameter buffers Pieria fills. Refusing a rate-control mode the driver doesn't list,
rather than falling back to another, keeps a host's request meaning the same thing on every
GPU. The segment shape and stream fields follow the Vulkan encoder's so a host gets the same
stream whichever path a GPU takes. Low-delay B pictures still refer only to the picture
before (list 1 holds the same picture), so segments keep their shape and no picture waits for
a later one; they add only bi-prediction from two blocks of that picture. Some low-power H.265
encoders accept nothing else, and P pictures stay wherever a driver takes them.

Date: 2026-12-27
