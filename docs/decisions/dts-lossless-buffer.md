Decision: For [DTS-HD Master Audio](dts-lossless.md), allow XLL frames
to cross extension substreams at 48 kHz. Keep the single-packet API
strict. Use a separate buffer for each continuous audio stream.

Use the first asset and check the substream header CRC before trusting
its XLL bytes. Append the component bytes in order. The sync offset and
decoder delay in ETSI TS 102 114 table 7-7 identify where a future frame
starts and how many frames precede it. Check each preceding frame's size
from the common header and require the boundaries to agree. Deliver only
the complete frame due for this packet, paired with this packet's core.
A packet that holds its own frame whole and nothing of the next bypasses
the buffer, at any rate the decoder takes, padding after it included.

Keep at most 64 KiB of XLL data and allow at most 32 packets of delay.
After an indexed Matroska or MP4 seek, allow up to 32 continuation
packets before an advertised sync. Start buffering there and prime the
core through the initial delay. The container supplies the time of the
first complete frame. Refuse an unsupported schedule, excess delay,
oversized buffer or incomplete due frame. Discard queued data on errors
and gaps. A stream that was under way is then picked up at its next
advertised sync, as after a seek, and the packets before that are
stepped over as damaged. A fresh stream cannot borrow the seek allowance.

Why: Lossless residuals can arrive early to keep the peak bitrate
within budget. One packet can contain a whole frame and the start of
another. Discarding the prefix breaks a later cut. Substituting the
core loses information and applying a residual to the wrong core can
corrupt the sound.

Date: 2026-12-23
