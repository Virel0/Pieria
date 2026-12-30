Decision: Video is decoded and encoded on the GPU first, on NVIDIA, AMD and Intel. Pieria
chooses the interface per GPU: Vulkan Video where the driver offers it by default, VA-API where
it doesn't, and NVENC/NVDEC as NVIDIA's fallback. Decided 2026-12-28: where NVENC is asked for,
NVDEC decodes beside it first, as pictures then stay on the GPU (`transcode.md`). Mesa's debug switches that reveal hidden
Vulkan Video support are for development only. A release that touches GPU code says which
vendors it was tested on.

Why: Hardware does the heavy video work where a server has a usable GPU; one without encodes
H.264 and H.265 on the processor (`h264-cpu-encoder.md`, `hevc-cpu-encoder.md`). Current
distribution Mesa hides Vulkan Video on older and smaller chips, such as Intel's Gen11 graphics
and AMD's integrated Raphael graphics, while VA-API works on them by default.

Date: 2026-12-04
