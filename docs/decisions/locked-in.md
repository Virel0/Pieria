Decision: On Linux, the `pieria` command locks itself in before it reads a byte of its input or
starts a thread. It works out from its arguments which files the job needs, opens its inputs,
makes its outputs, and gives up the rest for good: no other file, no network, no program. Neither
root nor a capability is needed, there is no option to turn it off, and a system that lacks a part
runs without that part. It's in `pieria-lock` and `pieria-cli`'s `locked` module, for x86-64 and
aarch64.

- **Three parts.** `no_new_privs`; Landlock, with every right the running kernel's version of it
  can refuse; and a seccomp filter. The filter refuses sockets of every kind (but for one,
  below), starting programs and processes, io_uring, tracing or reading other processes, mounts
  and namespaces, kernel modules, BPF, keys and changes to a file's mode, owner or times. It
  answers with an error and never kills.
- **What each job may open.** An input is opened before the lock and handed on, and can't be
  written. An output is the file the command names, or the folder. What a job opens later, it may
  open by path to read only: a WavPack correction file, the fonts for burned-in subtitles, and the
  few files in `/proc` and `/sys` that say how many processors are free. `probe`, `identify`,
  `keyframes` and `packets` may open nothing at all.
- **Finishing a file.** Landlock allows making, renaming and removing by folder, not by name. So a
  job that writes one file has it made before the lock, and splits off a small process that can do
  only that job's own renames and removals, asked for by number. It reads no media, is locked too,
  and ends with the job.
- **Jobs that may use a GPU** (`gpu`, `gpu-encode`, `nvenc-encode`, and `gpu-decode`, `trickplay`,
  `black-frames` and `transcode` unless told to work on the processor alone) load a driver, which
  opens files and devices of its own. They have a looser lock: libraries, the drivers' lists and
  settings, `/proc/self` and what the kernel says of the machine's devices, to read; `/dev/dri` and
  `/dev/nvidia*` to use. Still no network and no programs. The drivers' shader caches on disk are
  turned off, so there is nothing of theirs to write.
- **Where NVIDIA's devices are,** such a job gets two things more, as its CUDA library doesn't
  start without them (seen with driver 580). It may write below `/proc/self/task`, where a
  thread is named. And it may make, name and listen on a socket within the machine of the one
  kind CUDA makes (`SOCK_SEQPACKET`). Every connection is answered as if nobody were there, none
  that comes is taken, and sending and receiving stay refused, so nothing is reached through it.
- **What is on is told.** `pieria lock` takes the lock and prints one line of JSON: `full`, `files`
  (`full`, `partial` or `none`), `landlock` (the interface's version, or `null`), `network`,
  `programs` and `no_new_privileges`. Each comes from trying it, not from what the kernel says it
  has. `pieria --require-lock COMMAND ...` runs the command only if every part is on for its files,
  and gives status 6 otherwise, before reading anything.
- **`full` needs Linux 6.2**, whose Landlock (version 3) also refuses emptying a file. Between 5.13
  and 6.1 `files` is `partial`. On other systems every part is `none` or `false`.
- **Library crates never lock anything.** A lock holds a whole thread and all it starts, for good,
  so it would lock the app too. An app that reads files from strangers should run `pieria` as a
  process of its own, not link the crates.

Why: A decoder's mistake in a hostile file should cost that job, not the machine's other files or
its network. Pieria's own unsafe code is small, but graphics drivers are large and not Pieria's.

The filter is a list of what is refused, not of what is allowed. An allow list is tighter, but must
name every call of every C library and graphics driver to come: one that starts using a new call
would fail in a way that depends on the machine, which is how such a list ends up turned off.
Landlock already is an allow list where it matters, for files. What the refuse list could miss is a
call newer than itself, so calls numbered past those of Linux 6.13 are answered as calls the kernel
doesn't have, which C libraries are made to handle. `clone3` is answered so too, as its arguments are
out of a filter's sight; threads then start through `clone`, whose arguments the filter reads.

The shader caches are shared with the user's other programs, which would read what a turned job left
there. Without them a job that uses shaders compiles them each time: 0.45 s on a low-power machine.
Describing a file takes about 0.1 ms longer (`docs/benchmarks/2026-12-30-locked-in.md`).

Status 6 is its own because 4 tells a host to give the file to another tool, and a file that asked
for the lock shouldn't reach one without it.

What it doesn't do:

- A locked process can still see whether a path exists, and its size and times.
- A folder a job writes in can be read and changed whole, with an input that is in it.
- Descriptors the command was started with stay open: a host shouldn't pass on its own.
- It doesn't limit memory or processor time. Pieria's own limits do, and a host's.
- With a GPU job, the driver runs in the process, and the kernel's own driver is reached from it.
  Reading and splitting the file up can't have the tighter lock first in the same process: the
  driver is loaded after the file's kind is known, and Landlock only narrows. Nor is the lock
  tightened once the driver has loaded, as drivers load some of their parts at first use, and
  before Landlock's version 8 a rule doesn't reach threads the driver has already started.
- A driver outside the usual folders is found through `LD_LIBRARY_PATH`, `LIBVA_DRIVERS_PATH` and
  the Vulkan loader's variables, if set. Otherwise the job goes on as if the machine had no GPU.
- Some file systems, such as a desktop's folders shared into a container, give a file a new identity
  each time it's opened, which Landlock then refuses. That is tried before the lock: there, files
  aren't locked, and `--require-lock` refuses the job.
- A job stopped by a signal leaves its unfinished files, as before. Its small process ends at once,
  and stays in the process list until the system's first process collects it, which a container
  whose first process collects none doesn't do.

Date: 2026-12-30
