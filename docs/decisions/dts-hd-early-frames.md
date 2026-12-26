Decision: Allow the [DTS-HD lossless buffer](dts-lossless-buffer.md)
to hold up to 96 KiB per stream when multiple frames arrive early.
Keep the 64 KiB limit for each queued component and each frame. Require
two consecutive valid common headers before using the extra space.
Keep the existing checks on header CRCs, packet order, the 32-packet
delay, sample rate and frame boundaries. Drop the queue on refusal.

Check sizes before copying. Request only the next power of two up to
96 KiB of vector capacity, so crossing 64 KiB cannot double storage
to 128 KiB. The queue grows only when a packet needs the extra room.
The single-frame path still borrows its input directly.

Why: A 48 kHz stream can need 94,300 bytes in flight while each
residual is small and the timing stays within the existing limits.
Refusing those packets stops playback late in the track. Releasing
a residual early would apply it to the wrong core frame.

Date: 2026-12-25
