# Changelog entries waiting for a release

Each pull request with a change worth a line in the changelog adds its own file here instead of
editing the changelog, so two pull requests never change the same lines. Name it after the
change (`matroska-reader.md`) and write the entries under Keep a Changelog's headings: Added,
Changed, Deprecated, Removed, Fixed or Security. An entry starts with `- `, and its further lines
are indented two spaces:

```markdown
### Added

- Reading Matroska and WebM files: tracks, chapters, attachments and tags.
```

A release joins them under the new version and removes the files. This README isn't joined.
