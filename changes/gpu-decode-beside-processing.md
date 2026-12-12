### Changed

- Vulkan Video's H.264, H.265 and AV1 decoders decode the next pictures while earlier ones go
  through the picture shader (scaling, tone mapping, burn-in, Dolby Vision profile 5's pass),
  where the device's decode and compute queues are separate: each picture's processing runs on
  the compute queue under a second timeline semaphore, after its copy out of the decoded
  picture. The pictures put out are the same, byte for byte, in the same order. On the low-power
  GPU measured, `pieria gpu-decode` with processing took 7 to 17 % less wall time; decoding
  without processing is unchanged.
