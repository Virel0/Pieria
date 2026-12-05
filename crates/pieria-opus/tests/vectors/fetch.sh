#!/bin/sh
# Fetches the Opus test vectors of RFC 8251 (section 11) from opus-codec.org into this folder,
# checks the archive against its SHA-256, and unpacks it into opus_newvectors/, which git
# ignores. The vectors are twelve bit streams in opus_demo's format, each with the reference
# decoder's 48 kHz stereo output (.dec) and the output without CELT's phase inversion (m.dec).
# Run it from this folder; the vector tests skip nothing and fail without it.
set -eu

url=https://opus-codec.org/static/testvectors/opus_testvectors-rfc8251.tar.gz
sum=6b26a22f9ba87b2b836906a9bb7afec5f8e54d49553b1200382520ee6fedfa55
archive=opus_testvectors-rfc8251.tar.gz

if [ ! -f "$archive" ]; then
  curl -sSfL -o "$archive.part" "$url"
  mv "$archive.part" "$archive"
fi
if command -v sha256sum >/dev/null 2>&1; then
  got=$(sha256sum "$archive" | cut -d' ' -f1)
else
  got=$(shasum -a 256 "$archive" | cut -d' ' -f1)
fi
if [ "$got" != "$sum" ]; then
  echo "checksum mismatch for $archive: $got" >&2
  exit 1
fi
rm -rf opus_newvectors
tar -xzf "$archive"
