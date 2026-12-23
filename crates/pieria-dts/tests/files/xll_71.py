"""Write a periodic 7.1 test bed for host AAC fragments with one tone per speaker."""

from math import sin, tau
from pathlib import Path

from xll_writer import encode, substream, xll_frame

# XLL carries centre, left, right, LFE, rear pair, side pair in bit order.
# Each plane completes a whole number of cycles in 512 samples so that the
# file can loop without a discontinuity. The LFE plays 93.75 Hz at 48 kHz.
bed = dict(nch=8, bits=16, mask=0x7A7, fixed=[2] * 8)
pcm = [[round(8192 * sin(tau * cycles * i / 512)) for i in range(512)]
       for cycles in (5, 3, 4, 1, 6, 7, 8, 9)]
frame = xll_frame([bed], [encode(bed, pcm)])
data = substream(frame, 8, 16, 0x84B, core=False)
Path(__file__).with_name("xll-71.dtshd").write_bytes(data * 4)
