Decision: With both --api vaapi and --encoder vaapi on transcode,
allow the driver to resize AVC and HEVC to even
dimensions and change picture depth. Check both the requested settings
and the dimensions and depth resolved from the source. Keep colour,
range and chroma siting. Use the same plain processing check as the
automatic route. Decline a named filter, colour conversion, tone map
or subtitle burn. Other explicit decoder combinations keep their
existing restrictions. Do not silently switch APIs.

Why: Converting Main 10 to H.264 requires a depth change even when the
picture stays the same size. Scaling HD also requires processing. The
driver path already handles these operations under automatic selection.
Being able to request it explicitly lets a host check that a particular
device can handle the whole job and a late seek.

Date: 2026-12-26
