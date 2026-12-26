Decision: In the fixed-point core of [DTS lossless decoding](dts-lossless.md),
clear the current frame's slots in every channel of the core and each
extension set. Keep clearing inactive channels because prediction takes
history from them too. After adding XBR, check every band of every slot
the synthesis banks will read. Use each set's own channel count and the
core's slot count, just as synthesis does. Reject dimensions beyond the
allocated banks. For the 64-band bank, check the ambiguous scaling
threshold with the same magnitude sum used for the other limits.

Why: The decoder allocates 128 slots per channel. A 512-sample core uses
only 16. Checking empty slots and clearing them repeatedly cost time on
every decoded frame. Each later frame clears its entire input range
before decoding, including any slots it uses beyond the previous frame.
The limits on individual values and the magnitude sum are unchanged.

Date: 2026-12-25
