### Changed

- HE-AAC's SBR writes each part of the slots it joins for synthesis once, in place: HE-AAC
  decodes in 1 % to 5 % less time on x86-64, with the same samples, bit for bit.
