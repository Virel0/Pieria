### Added

- `pieria lock` prints which parts of the command's lock are on: files, network, programs.
- `pieria --require-lock COMMAND ...` runs a command only where every part of the lock is on, and
  gives status 6 otherwise.

### Security

- On Linux, the `pieria` command locks itself in before it reads a file: it can open no file but
  those its arguments name, no socket, and no program. A job that uses a GPU can also read the
  graphics driver's files and use its devices.
