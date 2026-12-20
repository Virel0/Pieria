# Attachments and cover pictures as ffprobe lists them, observed

ffprobe 9.0.2 was run with `-show_streams` on Matroska files ffmpeg 9.0.2 wrote with `-attach`,
and on FLAC, MP3 and M4A files it wrote with a JPEG or PNG mapped in as the cover
(`-disposition:v attached_pic`); `crates/pieria-probe/tests/files/make.sh` makes the `cover.*`
files.

- **Numbering.** ffprobe lists a file's tracks first, then its attachments and pictures in the
  file's order: Matroska audio, then a JPEG, a font and a PNG attachment gave streams 0 to 3.
  A FLAC, MP3 or M4A file's cover came after its audio stream, as stream 1.
- **An MP4 file's covers** were numbered where the movie's user data (`udta`, holding the
  `covr` item) lies among its tracks, not after them. ffmpeg writes it after the tracks; moved
  by hand before the one track of `cover.m4a`, the cover was stream 0 and the audio stream 1;
  between the two audio tracks of another M4A file, the cover was stream 1 and the second
  track stream 2.
- **Pictures.** Matroska attachments of type `image/jpeg`, `image/png`, `image/gif` and
  `image/tiff` were listed as video streams (`mjpeg`, `png`, `gif`, `tiff`) marked
  `attached_pic`; ones of type `image/bmp`, `image/webp`, `image/jpg` and `image/x-png` as
  attachments. Every FLAC picture block, ID3v2 `APIC` frame (in ID3v2.4 and ID3v2.3 tags) and
  MP4 `covr` item was a video stream marked `attached_pic`. Each picture is one packet, the
  picture's bytes: 224 for the JPEG, 103 for the PNG.
- **Attachments.** Others were `attachment` streams, their `extradata_size` the attachment's
  size (15 for the stand-in font), with `filename` and `mimetype` tags.
- **Names.** A Matroska attachment's file name was its `filename` tag; a FLAC picture's
  description was its `title` tag (`Front`).
