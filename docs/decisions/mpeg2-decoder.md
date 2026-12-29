Decision: Pieria decodes MPEG-2 video on the processor in its own crate, `pieria-mpeg2`,
written from ITU-T H.262 (02/2000), the edition the ITU offers free (later editions need an
account), with no other decoder's code read. It decodes Main profile and the 4:2:2 profile at
every level: 4:2:0 and 4:2:2, progressive and interlaced sequences, frame and field pictures,
frame, field, dual-prime and 16 × 8 prediction, both scans, both quantiser scales, downloaded
weighting matrices, every intra DC precision, skipped macroblocks and concealment motion vectors.
It refuses 4:4:4 and the scalable extensions as unsupported, and passes over
picture types and extensions H.262 reserves. Its inverse DCT is Annex A's exact transform
(`mpeg2-idct.md`).

Frames come out in display order (6.1.1.11): a B-frame as soon as it is decoded, a reference
frame when the next one is. Pictures that predict from a frame the stream doesn't hold are
passed over and counted: P- and B-pictures before the first I-frame, and the B-pictures of an
open group of pictures that the stream starts in. So are pictures before the first sequence
header, as where a recording starts part way through a group; a stream with no sequence header at
all is refused. The B-pictures right after the first I-frame
after a group of pictures header with `broken_link` set are left out too, as 6.3.8 allows; with
`closed_gop` set they decode from the I-frame alone. A picture with no slice, or without its
picture coding extension, is passed over rather than concealed whole. A field picture whose
second field never comes leaves a frame whose other field is concealed.

Damage inside a slice doesn't stop the decoder: the slice ends at the first code no table has,
value out of range, macroblock past its row or read past its end, and every macroblock no slice
decoded is concealed once the picture's slices are done. H.262 leaves concealment to the decoder
(7.6.3.9); Pieria predicts such a macroblock from the nearest earlier reference frame, moved by
the concealment motion vector of the intra macroblock above it where one was sent, as 7.6.3.9
suggests, or else not moved; with no reference frame it is mid-grey. Predictions that a damaged
stream points outside the picture read its nearest edge samples. The counts of damaged slices
and concealed macroblocks come out with the frames.

A picture's macroblock rows decode on worker threads (`threads.md`, "row-parallel decoding"):
every slice resets its predictors and stays within its row (6.1.2), and a picture reads only
reference frames, so each row decodes apart from the others. A worker decodes a row into a
buffer of its own, and the calling thread copies it into the frame, conceals what no slice
decoded and puts the frames out, so every thread count gives the same frames and counts.
Decided 2026-12-27: with workers, a finished frame is put out while the next picture's rows decode, so
it comes out a picture later than on one thread. Why: what takes the frames, such as a resize,
kept every worker waiting. On sixteen arm64 cores a transcode of 720 pictures of 1920x818 to 720
lines took 1.04 s where it took 1.34 (ffmpeg 1.16), and the credits search 142 ms where it took 150
(ffmpeg 142), for one frame and one picture's rows more in memory.

The inverse DCT and forming predictions, the decoder's busiest loops, run with vector
instructions where the processor has them (SSE4.1 on x86-64, NEON on aarch64), under `simd.md`:
each beside its twin, which tests and the `mpeg2_twins` fuzz target compare it with, bit for bit.

Every allocation a stream can make large goes through `Limits`: each plane of a frame, and the
bytes the decoder holds of a picture being gathered. A frame of the sequence's size is checked
against the limits when the sequence starts.

`pieria decode IN -o OUT [--threads N]` decodes an elementary stream, or the first MPEG-2 video
stream of a transport stream, to raw planes or YUV4MPEG2, at the stream's frame rate: a frame is
written once for each frame period that starts while it is shown, which for
`repeat_first_field` means three field periods, or in a progressive sequence two or three frame
periods (6.3.10, 7.12). That gives the same frames in the same order as ffmpeg writes at the
same rate. The sequence display extension's colour description goes into the summary and into
the YUV4MPEG2 header as `XCOLORPRIMARIES`, `XCOLORTRC` and `XCOLORMATRIX`, which have no
standard name in that format.

`pieria transcode` hands the decoder a frame of the file's at a time, tagged with its number
(`Decoder::set_tag`), and each frame comes out with the tag of the bytes its picture started in
(`Picture::tag`), so it is timed by the file and not by the frame rate (`transcode.md`).

`pieria_mpeg2::jobs` runs the same decoder without decoding (Decided 2026-12-25): each picture comes
out as a job for a GPU, with the slot its frame goes into, the slots of its references, its matrices
in the order the stream sends them, and its slices with the length of their headers. It keeps three
slots: two references and the picture being decoded. What the stream lacks is made up, so that a GPU
always has a whole picture and a frame for each reference (`gpu-vaapi.md`). The tests decode whole
streams from these jobs alone and get the decoder's own frames.

Why: MPEG-2 is the video of DVDs and of television recordings, and decoding it on the processor
lets Pieria take those files where no GPU decodes them. H.262's patents have expired and its
2000 edition is free, so Pieria can write the decoder from the specification as the plan says.
Concealing instead of stopping matches what viewers expect of broadcast recordings, which often
start mid-stream or carry damage. Decoding rows in parallel needs no change to the bitstream
reading and keeps one thread in charge of everything shared.

Date: 2026-12-10

Update 2026-12-28

`pieria-mpeg2` decodes MPEG-1 video too, from the differences H.262 lists in its clause D.9 and
what `docs/observations/mpeg1.md` says was checked against ffmpeg. A sequence header with no
extension after it starts MPEG-1. Its slices may run over several rows. A picture where one may
decodes on one thread; where each row has its own slice, as ffmpeg writes them, the rows go to the
threads as MPEG-2's do. D-pictures, which hold only previews and which H.262 leaves out, are refused as unsupported. So is
MPEG-1 within an MPEG-2 stream, and all of it where the decoder's work is for a GPU. Why: The files are
small (352 x 240 on a Video CD) and rare, so another crate for them would be code without a gain, and a decoder for MPEG-2 has everything else they need.
