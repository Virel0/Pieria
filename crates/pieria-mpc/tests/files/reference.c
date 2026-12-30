/* Decodes files with the makers' decoder, libmpcdec, for reference.txt and reference.f32: each
 * file's line on standard output gives its name, sample rate, channels and samples, and descriptor
 * 3 gets every 61st of its samples, interleaved, as floats, one file's after another's. */
#include <mpc/mpcdec.h>
#include <stdio.h>
#include <unistd.h>

int main(int count, char **names) {
  FILE *values = fdopen(3, "wb");
  if (!values) return 1;
  static MPC_SAMPLE_FORMAT samples[MPC_DECODER_BUFFER_LENGTH];
  for (int i = 1; i < count; i++) {
    mpc_reader reader;
    mpc_streaminfo info;
    mpc_frame_info frame = {.buffer = samples};
    unsigned long all = 0;
    if (mpc_reader_init_stdio(&reader, names[i]) < 0) return 1;
    mpc_demux *demux = mpc_demux_init(&reader);
    if (!demux) return 1;
    mpc_demux_get_info(demux, &info);
    while (mpc_demux_decode(demux, &frame), frame.bits != -1)
      for (unsigned k = 0; k < frame.samples * info.channels; k++, all++)
        if (all % 61 == 0) fwrite(&samples[k], sizeof(float), 1, values);
    printf("%s %u %u %lu\n", names[i], info.sample_freq, info.channels, all / info.channels);
    mpc_demux_exit(demux);
    mpc_reader_exit_stdio(&reader);
  }
  return fclose(stdout) || fclose(values);
}
