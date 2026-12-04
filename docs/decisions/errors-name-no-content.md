Decision: Pieria's errors say what is wrong and where in the data, in bytes: the data ended
early, broke its format's rules, used something Pieria doesn't handle, went past a limit, or
couldn't be read. Their descriptions are fixed strings in Pieria's code, never text taken from
the file.

Why: An app logs the errors it gets. Fixed descriptions mean a file's path, title or tags can't
reach a log through Pieria.

Date: 2026-12-04
