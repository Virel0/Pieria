Decision: `pieria_subs::Dvb` decodes DVB subtitles from ETSI EN 300 743 V1.6.1 (2018-10, free
from ETSI), for the composition and ancillary pages that Matroska's CodecPrivate or the
subtitling descriptor names, or every page when neither is known. A packet's data may start
with the PES data field's identifier and stream ID (0x20 0x00) or go straight to segments.

It keeps the standard's decoder model: regions are buffers of 2-, 4- or 8-bit pixels, filled
with their background colour when their composition says so, and objects are drawn into every
region that lists them as their data comes. Each object is decoded once: straight into its
region when it's placed once, as usual, or else into runs (a progressive one into its bitmap)
then painted at each of its placements; each placement's
work (the runs or rows walked and the region's pixels) counts against one allocation's limit
per display set, so a stream can't multiply the work by repeating placements; `Dvb::peak_work`
reports it. Pixel code strings of each depth go through the
default or redefined map tables into deeper regions and the reductions of clause 9 into
shallower ones. The non-modifying colour leaves a pixel alone when its CLUT entry, after any map
or reduction, is 1. Progressively coded objects (V1.6.1) are inflated and unfiltered as PNG
rows. Character objects need a broadcaster's character table, which the standard doesn't
define, so they aren't drawn. CLUT families start from the default contents of clause 10 and
take CLUT definition entries in both ranges. Y′CbCr becomes RGB by BT.601's matrix, as 7.2.4
says, with ten-bit fixed point (`picture-subtitles.md`); Y of 0 is fully transparent, and T is
taken off full opacity. A display definition sets the frame's size (720 × 576 without one) and
its window offsets every region. A page in "mode change" state starts an epoch and drops all
regions and CLUTs. An end of display set segment gives the picture: the regions the page shows,
in their CLUTs, from the display set's first packet, for the page's time-out, or with no end
when the time-out is 0. A display set's segments all carry one presentation time (5.1.2), and
7.2.6 lets a decoder do without the end segment, so a packet with another time bringing the
page's segments also completes the display set before it. A refused segment drops the display
set it belongs to, and the next one starts at its own time. A container's duration isn't used: the page's time-out is the stream's
own. Regions, their objects, the bytes all regions take, the runs of one object, the work of a
display set's placements and the bytes of one picture's rectangles (`picture-subtitles.md`) are
held within `Limits`.

Where Pieria and ffmpeg differ (`docs/observations/picture-subtitles.md`), Pieria follows the
standard: a CLUT family the stream never defines takes the default contents (ffmpeg uses other
colours); 4- and 8-bit codes in a 2-bit region are reduced (ffmpeg drops the display set); the
non-modifying colour leaves its pixels in place (ffmpeg draws the rest of the line that many
pixels early); a filled region without objects shows its background (ffmpeg leaves it out);
progressive objects are drawn (ffmpeg leaves them out); a time-out of 0 gives no end (ffmpeg's
end is the start).

Why: DVB subtitles come in broadcast recordings, which Melete serves. The standard is free and
complete, so Pieria follows it, and its colours and timings are ffmpeg's wherever ffmpeg follows
it too.

Date: 2026-12-10
