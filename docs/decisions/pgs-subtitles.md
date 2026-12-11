Decision: `pieria_subs::Pgs` decodes Blu-ray presentation graphics (PGS). PGS has no public
specification; it is written from these public descriptions, and from ffmpeg run as a black box
where they leave a choice open (`docs/observations/picture-subtitles.md`); no decoder's source was
read:

- The community description of the segments, their fields and the run-length code: "Presentation
  Graphic Stream (SUP files) BluRay Subtitle Format",
  https://blog.thescorpius.com/index.php/2017/07/15/presentation-graphic-stream-sup-files-bluray-subtitle-format/
- US patent 7,912,305 B1 (the run-length code, and objects sent in pieces with first and last
  flags), https://patents.google.com/patent/US7912305B1/en
- US patent 8,490,017 B2 (composition states, and the cropping rectangle in the object's own
  coordinates drawn at the object's position), https://patents.google.com/patent/US8490017B2/en
- Matroska's subtitle notes for `S_HDMV/PGS` (a segment's time is its block's; a block may have
  a duration), https://www.matroska.org/technical/subtitles.html

The decoder reads segments as containers carry them (type, size, body). A composition starts a
display set at its packet's time; an epoch start drops the objects and palettes held before.
Palettes keep entries a later palette segment doesn't set. Objects are put together from their
pieces up to the length the first piece declares. The end segment gives the picture: each placed
object the epoch holds, cropped when its flag (0x80) says, forced when its flag (0x40) says, in
the composition's palette, lasting the packet's duration where the container gives one, else
until the next picture. Windows are read past: they bound what a player redraws, and objects
place themselves. An object the epoch doesn't hold is left out of the picture. Everything a
stream can make large (an object's data and pixels, all objects held at once, the objects
placed, the bytes of one picture's rectangles, as `picture-subtitles.md` says, and the work of
one display set, object pixels decoded plus rectangle pixels copied, which `Pgs::peak_work` reports)
is held within `Limits`.

Where Pieria and ffmpeg differ: ffmpeg ignores the cropping rectangle and shows the whole object;
Pieria crops, as the patent describes.

Why: PGS is how Blu-ray discs and their rips carry subtitles, and Melete and Mneme need them as
pictures with times. Following the patents for cropping shows what the disc's author meant; every
other choice gives what ffmpeg gives, so players see no change.

Date: 2026-12-10
