Decision: Pieria shows a file's pictures the way its display matrix says, as ffmpeg does by default
(`docs/observations/display-matrix.md`). Decided 2026-12-29.

- **The probe** reports a video stream's `rotation` in ffprobe's terms: degrees counterclockwise
  with the fraction left out, half a turn as -180, and none where ffprobe lists no matrix. `mirrored`
  says the matrix also mirrors, which ffprobe leaves to be read from the matrix. `width`, `height`
  and `sample_aspect_ratio` stay the coded picture's, as ffprobe's do. A report saved before these
  fields were added reads as not turned.
- **`transcode`** makes upright pictures: flipped top to bottom where mirrored, then turned
  counterclockwise. The size and pixel shape are the upright picture's, `--scale` and
  `--height` ask for its sides, and burned-in subtitles are laid out for it. A Matroska output loses
  the source's projection and swaps its display size, so it isn't turned twice. `trickplay` and
  `black-frames` turn theirs too.
- **How:** pictures are scaled, tone-mapped and burned into as they're coded, with the sides asked
  for swapped and the subtitles' bitmaps turned the other way, and only then turned, right before
  the encoder (`pieria_scale::Turn`). The turn moves samples in 16 by 16 tiles and changes none.
- **On every route** the turn is made in host memory by the processor, whichever of Vulkan Video,
  VA-API, NVDEC or the processor decodes. Pictures to be turned are never left on the GPU for NVENC
  or lent to VA-API's encoder, the two routes that skip host memory, and are copied out instead.
- **Angles between quarter turns** are refused with status 4, so the host runs ffmpeg, which draws
  the picture turned inside its old size.
- **`decode` and `gpu-decode`** still write pictures as they're coded: they're for comparing a
  decoder's samples.
- **Copies** keep the turn where ffmpeg's do: fMP4 takes the source's matrix, or one made from
  Matroska's projection, and Matroska a projection, mirror images too. MPEG-TS has nowhere to say
  it, so a host that wants a turned file upright in MPEG-TS must transcode it, or copy it into fMP4.

Why: phones store upright video on its side with a matrix, and ffmpeg, which hosts ran before,
turns it without being told, so a host would get sideways video from the same command. There is no
flag, as nothing asks for unturned pictures. Turning last keeps one path for every decoder and
filter, and an unturned file takes none of it. A shader that turns while it scales would save the
copy to host memory on the GPU routes; it isn't written, since it must be tested on those GPUs. The
order differs from ffmpeg's, which turns first and scales after; it makes no difference to what is
seen, as measured.

Measured 2026-12-29 on the processor, against ffmpeg 9.0.2's turned pictures: H.264 from 8 bits at
`--qp 8` is within 56.5 to 56.7 dB (PSNR of luma) in every turn and mirror image, and 56.4 dB unturned;
H.265 of 10 bits 56.7 to 56.8 dB. Scaled to 160 rows it's 53.4 dB, and 53.6 dB unturned. Turning 20
seconds of 1080p by 90 degrees while encoding H.264 at 6 Mb/s took 1.05 s and 319 MB at most, against
ffmpeg's 1.16 s and 800 MB with x264's `veryfast`; unturned, 0.75 s, and 0.74 s before this change
(medians of 9 runs taken in turn, on a machine with other work). The turn itself is about 0.6 ms a
picture, on the thread that hands pictures to the encoder.

Date: 2026-12-29
