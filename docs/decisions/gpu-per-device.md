Decision: Video is decoded and encoded on the GPU first, on NVIDIA, AMD and Intel. Pieria
chooses the interface per GPU: Vulkan Video where the driver offers it by default, VA-API where
it doesn't, and NVENC/NVDEC as NVIDIA's fallback. Mesa's debug switches that reveal hidden
Vulkan Video support are for development only. A release that touches GPU code says which
vendors it was tested on.

Why: Hardware does the heavy video work, so Pieria needs no CPU H.264 or HEVC encoder. Tests on
an Intel Gen11 chip, AMD's Raphael integrated graphics and an RTX 5060 Ti showed that current
distribution Mesa hides Vulkan Video on older and smaller chips, where VA-API works by default.

Date: 2026-12-04
